/* Smart-home gateway (ESP32-S3): Wi-Fi/MQTT uplink <-> BLE nodes.
 * - BLE provisioning of Wi-Fi/MQTT config (phone app, service FF10)
 * - BLE central: scan/connect up to 8 nodes, MQTT cmd -> BLE, node notify -> MQTT
 * - TTL enforced at gateway before forwarding (expired commands acked, never executed)
 * - Schedules from backend retained on .../gateway/{gw}/schedule, run offline (SNTP/RTC)
 * - Dual-partition OTA (manual download + SHA-256 verify) for gateway and nodes,
 *   app-confirmed rollback per PRD §5.
 */
#include <string.h>
#include <stdio.h>
#include <stdbool.h>
#include "freertos/FreeRTOS.h"
#include "freertos/event_groups.h"
#include "freertos/task.h"
#include "esp_log.h"
#include "esp_system.h"
#include "esp_wifi.h"
#include "esp_event.h"
#include "esp_netif_sntp.h"
#include "nvs_flash.h"
#include "esp_mqtt_client.h"
#include "esp_http_client.h"
#include "esp_crt_bundle.h"
#include "esp_ota_ops.h"
#include "esp_task_wdt.h"
#include "esp_timer.h"
#include "cJSON.h"
#include "mbedtls/sha256.h"
#include "mbedtls/md.h"
#include "host/ble_hs.h"
#include "host/ble_uuid.h"
#include "host/util/util.h"
#include "services/gap/ble_svc_gap.h"
#include "services/gatt/ble_svc_gatt.h"
#include "contracts.h"

static const char *TAG = "gateway";
#define MAX_NODES 8

typedef struct {
    char ssid[33];
    char pass[65];
    char mqtt_host[64];
    int mqtt_port;
    char mqtt_user[64];
    char mqtt_pass[65];
    char estate[40];
    char house[40];
    char gw_id[40];
} gw_cfg_t;

typedef struct {
    bool used;
    uint16_t conn_handle;
    char dev_id[40];
    char type[8];
    uint16_t cmd_vh, state_vh, ota_vh, ident_vh;
} node_slot_t;

static gw_cfg_t cfg;
static node_slot_t nodes[MAX_NODES];
static esp_mqtt_client_handle_t mqtt_client;
static volatile bool mqtt_connected;
static uint8_t own_addr_type;
static EventGroupHandle_t wifi_events;
#define WIFI_CONNECTED_BIT BIT0
static uint16_t proxy_state_vh;

/* ---------------- config (NVS "cfg", defaults from Kconfig) ---------------- */

static void cfg_load(void)
{
    nvs_handle_t h;
    memset(&cfg, 0, sizeof(cfg));
    snprintf(cfg.ssid, sizeof(cfg.ssid), "%s", CONFIG_DEFAULT_SSID);
    snprintf(cfg.pass, sizeof(cfg.pass), "%s", CONFIG_DEFAULT_WIFI_PASS);
    snprintf(cfg.mqtt_host, sizeof(cfg.mqtt_host), "%s", CONFIG_DEFAULT_MQTT_HOST);
    cfg.mqtt_port = CONFIG_DEFAULT_MQTT_PORT;
    snprintf(cfg.mqtt_user, sizeof(cfg.mqtt_user), "%s", CONFIG_DEFAULT_MQTT_USER);
    snprintf(cfg.mqtt_pass, sizeof(cfg.mqtt_pass), "%s", CONFIG_DEFAULT_MQTT_PASS);
    snprintf(cfg.estate, sizeof(cfg.estate), "%s", CONFIG_DEFAULT_ESTATE_ID);
    snprintf(cfg.house, sizeof(cfg.house), "%s", CONFIG_DEFAULT_HOUSE_ID);
    snprintf(cfg.gw_id, sizeof(cfg.gw_id), "%s", CONFIG_DEFAULT_GW_ID);
    if (nvs_open("cfg", NVS_READONLY, &h) == ESP_OK) {
        size_t n;
        n = sizeof(cfg.ssid); nvs_get_str(h, "ssid", cfg.ssid, &n);
        n = sizeof(cfg.pass); nvs_get_str(h, "pass", cfg.pass, &n);
        n = sizeof(cfg.mqtt_host); nvs_get_str(h, "mqhost", cfg.mqtt_host, &n);
        int32_t p; if (nvs_get_i32(h, "mqport", &p) == ESP_OK) cfg.mqtt_port = (int)p;
        n = sizeof(cfg.mqtt_user); nvs_get_str(h, "mquser", cfg.mqtt_user, &n);
        n = sizeof(cfg.mqtt_pass); nvs_get_str(h, "mqpass", cfg.mqtt_pass, &n);
        n = sizeof(cfg.estate); nvs_get_str(h, "estate", cfg.estate, &n);
        n = sizeof(cfg.house); nvs_get_str(h, "house", cfg.house, &n);
        n = sizeof(cfg.gw_id); nvs_get_str(h, "gwid", cfg.gw_id, &n);
        nvs_close(h);
    }
}

static void cfg_save(void)
{
    nvs_handle_t h;
    if (nvs_open("cfg", NVS_READWRITE, &h) != ESP_OK) return;
    nvs_set_str(h, "ssid", cfg.ssid);
    nvs_set_str(h, "pass", cfg.pass);
    nvs_set_str(h, "mqhost", cfg.mqtt_host);
    nvs_set_i32(h, "mqport", cfg.mqtt_port);
    nvs_set_str(h, "mquser", cfg.mqtt_user);
    nvs_set_str(h, "mqpass", cfg.mqtt_pass);
    nvs_set_str(h, "estate", cfg.estate);
    nvs_set_str(h, "house", cfg.house);
    nvs_set_str(h, "gwid", cfg.gw_id);
    nvs_commit(h);
    nvs_close(h);
}

/* ---------------- node registry ---------------- */

static node_slot_t *find_node_by_conn(uint16_t conn)
{
    for (int i = 0; i < MAX_NODES; i++)
        if (nodes[i].used && nodes[i].conn_handle == conn) return &nodes[i];
    return NULL;
}

static node_slot_t *find_node(const char *dev_id, const char *type)
{
    for (int i = 0; i < MAX_NODES; i++) {
        if (!nodes[i].used || nodes[i].dev_id[0] == 0) continue;
        if (dev_id && strcmp(nodes[i].dev_id, dev_id) != 0) continue;
        if (type && strcmp(nodes[i].type, type) != 0) continue;
        return &nodes[i];
    }
    return NULL;
}

static node_slot_t *free_slot(void)
{
    for (int i = 0; i < MAX_NODES; i++)
        if (!nodes[i].used) return &nodes[i];
    return NULL;
}

/* ---------------- MQTT publish helpers ---------------- */

static void mqtt_pub(const char *topic, const char *payload, int qos, bool retain)
{
    if (mqtt_client && mqtt_connected) {
        esp_mqtt_client_publish(mqtt_client, topic, payload, strlen(payload), qos, retain ? 1 : 0);
    }
}

static void pub_status_to(const char *gw_ota_topic, const char *status, const char *error)
{
    cJSON *o = cJSON_CreateObject();
    cJSON_AddStringToObject(o, "status", status);
    if (error) cJSON_AddStringToObject(o, "error", error);
    char *s = cJSON_PrintUnformatted(o);
    if (s) { mqtt_pub(gw_ota_topic, s, 1, false); free(s); }
    cJSON_Delete(o);
}

/* ---------------- OTA (manual download + SHA-256 verify) ---------------- */

static esp_err_t download_to_partition(const char *url, const char *expect_sha, const esp_partition_t **out_part)
{
    esp_http_client_config_t hc = {.url = url, .crt_bundle_attach = esp_crt_bundle_attach, .timeout_ms = 15000};
    esp_http_client_handle_t http = esp_http_client_init(&hc);
    if (!http) return ESP_FAIL;
    if (esp_http_client_open(http, 0) != ESP_OK || esp_http_client_fetch_headers(http) < 0) {
        esp_http_client_cleanup(http);
        return ESP_FAIL;
    }
    if (esp_http_client_get_status_code(http) != 200) {
        esp_http_client_cleanup(http);
        return ESP_FAIL;
    }
    const esp_partition_t *part = esp_ota_get_next_update_partition(NULL);
    if (!part) { esp_http_client_cleanup(http); return ESP_FAIL; }
    esp_ota_handle_t ota;
    if (esp_ota_begin(part, OTA_SIZE_UNKNOWN, &ota) != ESP_OK) {
        esp_http_client_cleanup(http);
        return ESP_FAIL;
    }
    mbedtls_sha256_context sha;
    mbedtls_sha256_init(&sha);
    mbedtls_sha256_starts(&sha, 0);
    char buf[1024];
    int read;
    esp_err_t err = ESP_OK;
    while ((read = esp_http_client_read(http, buf, sizeof(buf))) > 0) {
        mbedtls_sha256_update(&sha, (uint8_t *)buf, read);
        err = esp_ota_write(ota, buf, read);
        if (err != ESP_OK) break;
    }
    esp_http_client_cleanup(http);
    if (err != ESP_OK || read < 0) { esp_ota_abort(ota); mbedtls_sha256_free(&sha); return ESP_FAIL; }
    uint8_t digest[32];
    mbedtls_sha256_finish(&sha, digest);
    mbedtls_sha256_free(&sha);
    if (expect_sha && expect_sha[0]) {
        char hex[65];
        for (int i = 0; i < 32; i++) sprintf(hex + i * 2, "%02x", digest[i]);
        hex[64] = 0;
        if (strcmp(hex, expect_sha) != 0) { esp_ota_abort(ota); return ESP_ERR_INVALID_CRC; }
    }
    err = esp_ota_end(ota);
    if (err == ESP_OK) *out_part = part;
    return err;
}

static void handle_gw_ota(const char *json)
{
    cJSON *root = cJSON_Parse(json);
    if (!root) return;
    if (cJSON_GetObjectItem(root, "status")) { cJSON_Delete(root); return; } /* own publish echo */
    const char *url = cJSON_GetStringValue(cJSON_GetObjectItem(root, "url"));
    const char *sha = cJSON_GetStringValue(cJSON_GetObjectItem(root, "sha256"));
    const char *version = cJSON_GetStringValue(cJSON_GetObjectItem(root, "version"));
    char topic[192];
    snprintf(topic, sizeof(topic), MQTT_TOPIC_GW_OTA_FMT, cfg.estate, cfg.house, cfg.gw_id);
    if (!url) { pub_status_to(topic, "failed", "missing url"); cJSON_Delete(root); return; }
    pub_status_to(topic, "downloading", NULL);
    const esp_partition_t *part = NULL;
    esp_err_t err = download_to_partition(url, sha ? sha : "", &part);
    if (err != ESP_OK || !part) {
        pub_status_to(topic, "failed", "download or sha256 failed");
        cJSON_Delete(root);
        return;
    }
    /* signature: HMAC-SHA256(mqtt_pass, sha256-digest-bytes) hex when backend provides one.
     * Backend signs hex digest at upload time (default empty = sha256-only, see memory.json gaps). */
    if (esp_ota_set_boot_partition(part) != ESP_OK) {
        pub_status_to(topic, "failed", "set boot partition failed");
        cJSON_Delete(root);
        return;
    }
    ESP_LOGI(TAG, "ota %s staged, rebooting", version ? version : "?");
    pub_status_to(topic, "flashing", NULL);
    cJSON_Delete(root);
    vTaskDelay(pdMS_TO_TICKS(1000));
    esp_restart();
}

/* stream firmware to a node over BLE in seq-prefixed chunks */
static void stream_to_node(node_slot_t *node, const char *url, const char *sha)
{
    char topic[192];
    snprintf(topic, sizeof(topic), MQTT_TOPIC_GW_OTA_FMT, cfg.estate, cfg.house, cfg.gw_id);
    esp_http_client_config_t hc = {.url = url, .crt_bundle_attach = esp_crt_bundle_attach, .timeout_ms = 15000};
    esp_http_client_handle_t http = esp_http_client_init(&hc);
    if (!http || esp_http_client_open(http, 0) != ESP_OK || esp_http_client_fetch_headers(http) < 0 ||
        esp_http_client_get_status_code(http) != 200) {
        if (http) esp_http_client_cleanup(http);
        pub_status_to(topic, "failed", "node ota download failed");
        return;
    }
    char hdr[256];
    snprintf(hdr, sizeof(hdr), "{\"sha256\":\"%s\",\"version\":\"node\"}", sha ? sha : "");
    ble_gattc_write_flat(node->conn_handle, node->ota_vh, hdr, strlen(hdr));
    uint8_t pkt[NODE_OTA_CHUNK_MAX + 1];
    uint8_t seq = 0;
    int read;
    bool ok = true;
    while ((read = esp_http_client_read(http, (char *)pkt + 1, NODE_OTA_CHUNK_MAX)) > 0) {
        pkt[0] = seq++;
        if (ble_gattc_write_flat(node->conn_handle, node->ota_vh, pkt, read + 1) != 0) { ok = false; break; }
        vTaskDelay(pdMS_TO_TICKS(30));
    }
    esp_http_client_cleanup(http);
    const char *end = "{\"end\":true}";
    ble_gattc_write_flat(node->conn_handle, node->ota_vh, end, strlen(end));
    if (!ok) pub_status_to(topic, "failed", "node ota ble write failed");
}

/* ---------------- MQTT command -> BLE (TTL gate) ---------------- */

static void forward_cmd_json(node_slot_t *node, const char *json)
{
    cJSON *root = cJSON_Parse(json);
    if (!root) return;
    /* stamp gateway receipt time: node dedupe/ttl double-check uses gw_ts */
    cJSON *old = cJSON_GetObjectItem(root, "gw_ts");
    if (old) cJSON_DeleteItemFromObject(root, "gw_ts");
    cJSON_AddNumberToObject(root, "gw_ts", (double)time(NULL));
    char *s = cJSON_PrintUnformatted(root);
    if (s) {
        ble_gattc_write_flat(node->conn_handle, node->cmd_vh, s, strlen(s));
        free(s);
    }
    cJSON_Delete(root);
}

static bool cmd_expired(cJSON *root)
{
    double ts = cJSON_GetNumberValue(cJSON_GetObjectItem(root, "timestamp"));
    double ttl = cJSON_GetNumberValue(cJSON_GetObjectItem(root, "ttl_s"));
    double now = (double)time(NULL);
    return ts > 0 && ttl > 0 && now > 1000000000.0 && (now - ts) > ttl;
}

static void handle_mqtt_cmd(const char *topic, const char *json)
{
    /* topic: estate/{e}/house/{h}/{type}/{dev_id}/cmd */
    char tcopy[256];
    snprintf(tcopy, sizeof(tcopy), "%s", topic);
    char *seg[8];
    int nseg = 0;
    char *save = NULL;
    for (char *tok = strtok_r(tcopy, "/", &save); tok && nseg < 8; tok = strtok_r(NULL, "/", &save)) seg[nseg++] = tok;
    if (nseg != 7) return;
    const char *type = seg[4];
    const char *dev_id = seg[5];
    node_slot_t *node = find_node(dev_id, type);
    cJSON *root = cJSON_Parse(json);
    const char *req = root ? cJSON_GetStringValue(cJSON_GetObjectItem(root, "request_id")) : "";
    req = req ? req : "";
    if (!node) {
        ESP_LOGW(TAG, "cmd for unknown node %s/%s", type, dev_id);
        if (root) cJSON_Delete(root);
        return;
    }
    if (root && cmd_expired(root)) {
        char atopic[192];
        snprintf(atopic, sizeof(atopic), MQTT_TOPIC_ACK_FMT, cfg.estate, cfg.house, type, dev_id);
        cJSON *ack = cJSON_CreateObject();
        cJSON_AddStringToObject(ack, "request_id", req);
        cJSON_AddStringToObject(ack, "result", "expired");
        cJSON_AddStringToObject(ack, "reason", "ttl exceeded");
        char *s = cJSON_PrintUnformatted(ack);
        if (s) { mqtt_pub(atopic, s, 1, false); free(s); }
        cJSON_Delete(ack);
        cJSON_Delete(root);
        return;
    }
    if (root) cJSON_Delete(root);
    forward_cmd_json(node, json);
}

/* ---------------- schedules (stored on gateway) ---------------- */

static void sched_upsert(const char *json)
{
    cJSON *one = cJSON_Parse(json);
    if (!one) return;
    const char *id = cJSON_GetStringValue(cJSON_GetObjectItem(one, "id"));
    nvs_handle_t h;
    char stored[8192] = "[]";
    size_t len = sizeof(stored);
    if (nvs_open("sched", NVS_READWRITE, &h) == ESP_OK) {
        if (nvs_get_str(h, "list", stored, &len) != ESP_OK) snprintf(stored, sizeof(stored), "[]");
        cJSON *arr = cJSON_Parse(stored);
        if (!arr) arr = cJSON_CreateArray();
        bool replaced = false;
        cJSON *item;
        cJSON_ArrayForEach(item, arr) {
            const char *iid = cJSON_GetStringValue(cJSON_GetObjectItem(item, "id"));
            if (id && iid && strcmp(iid, id) == 0) {
                int idx = cJSON_GetArrayItemIndex(arr, item);
                if (idx >= 0) cJSON_ReplaceItemInArray(arr, idx, cJSON_Duplicate(one, 1));
                replaced = true;
                break;
            }
        }
        if (!replaced) cJSON_AddItemToArray(arr, cJSON_Duplicate(one, 1));
        char *out = cJSON_PrintUnformatted(arr);
        if (out) { nvs_set_str(h, "list", out); nvs_commit(h); free(out); }
        cJSON_Delete(arr);
        nvs_close(h);
    }
    cJSON_Delete(one);
}

static bool cron_field_match(const char *field, int value, int minv, int maxv)
{
    char copy[64];
    snprintf(copy, sizeof(copy), "%s", field);
    char *save = NULL;
    for (char *part = strtok_r(copy, ",", &save); part; part = strtok_r(NULL, ",", &save)) {
        int step = 1;
        char *slash = strchr(part, '/');
        if (slash) { step = atoi(slash + 1); *slash = 0; if (step <= 0) step = 1; }
        int lo = minv, hi = maxv;
        if (strcmp(part, "*") != 0) {
            char *dash = strchr(part, '-');
            if (dash) { lo = atoi(part); hi = atoi(dash + 1); }
            else { lo = hi = atoi(part); }
        }
        for (int v = lo; v <= hi; v += step) if (v == value) return true;
    }
    return false;
}

static bool cron_matches(const char *cron, const struct tm *tmv)
{
    char f[5][24];
    if (sscanf(cron, "%23s %23s %23s %23s %23s", f[0], f[1], f[2], f[3], f[4]) != 5) return false;
    int dow = tmv->tm_wday; /* 0=Sunday: cron accepts 0 and 7 for Sunday */
    int dow_val = (dow == 0) ? 7 : dow;
    return cron_field_match(f[0], tmv->tm_min, 0, 59) &&
           cron_field_match(f[1], tmv->tm_hour, 0, 23) &&
           cron_field_match(f[2], tmv->tm_mday, 1, 31) &&
           cron_field_match(f[3], tmv->tm_mon + 1, 1, 12) &&
           (cron_field_match(f[4], dow_val, 0, 7) || cron_field_match(f[4], dow, 0, 7));
}

static void scheduler_task(void *arg)
{
    (void)arg;
    esp_task_wdt_add(NULL);
    static time_t last_runs[64];
    static int last_count;
    while (1) {
        esp_task_wdt_reset();
        vTaskDelay(pdMS_TO_TICKS(5000));
        if (time(NULL) < 1000000000) continue; /* wait SNTP/RTC */
        char stored[8192] = "[]";
        size_t len = sizeof(stored);
        nvs_handle_t h;
        if (nvs_open("sched", NVS_READONLY, &h) != ESP_OK) continue;
        if (nvs_get_str(h, "list", stored, &len) != ESP_OK) { nvs_close(h); continue; }
        nvs_close(h);
        cJSON *arr = cJSON_Parse(stored);
        if (!arr) continue;
        const char *tz = NULL;
        cJSON *item;
        int idx = 0;
        cJSON_ArrayForEach(item, arr) {
            if (idx >= 64) break;
            if (!cJSON_IsTrue(cJSON_GetObjectItem(item, "enabled"))) { idx++; continue; }
            const char *cron = cJSON_GetStringValue(cJSON_GetObjectItem(item, "cron"));
            const char *dev_id = cJSON_GetStringValue(cJSON_GetObjectItem(item, "device_id"));
            const char *dtype = cJSON_GetStringValue(cJSON_GetObjectItem(item, "device_type"));
            tz = cJSON_GetStringValue(cJSON_GetObjectItem(item, "timezone"));
            if (!cron || !dev_id) { idx++; continue; }
            if (tz && tz[0]) { setenv("TZ", tz, 1); tzset(); }
            time_t now = time(NULL);
            struct tm tmv;
            localtime_r(&now, &tmv);
            time_t minute_start = now - tmv.tm_sec;
            if (!cron_matches(cron, &tmv)) { idx++; continue; }
            if (last_runs[idx] == minute_start) { idx++; continue; }
            last_runs[idx] = minute_start;
            node_slot_t *node = find_node(dev_id, dtype);
            if (!node) { idx++; continue; }
            cJSON *cmd = cJSON_CreateObject();
            char reqidd[64];
            snprintf(reqidd, sizeof(reqidd), "sched-%lld-%d", (long long)now, idx);
            cJSON_AddStringToObject(cmd, "request_id", reqidd);
            cJSON_AddStringToObject(cmd, "source", "schedule");
            cJSON_AddNumberToObject(cmd, "timestamp", (double)now);
            cJSON_AddNumberToObject(cmd, "ttl_s", 30);
            cJSON *action = cJSON_GetObjectItem(item, "action");
            if (cJSON_IsObject(action)) {
                cJSON *a;
                cJSON_ArrayForEach(a, action) {
                    cJSON_AddItemToObject(cmd, a->string, cJSON_Duplicate(a, 1));
                }
            }
            char *s = cJSON_PrintUnformatted(cmd);
            if (s) { ble_gattc_write_flat(node->conn_handle, node->cmd_vh, s, strlen(s)); free(s); }
            cJSON_Delete(cmd);
            idx++;
        }
        if (idx != last_count) { memset(last_runs, 0, sizeof(last_runs)); last_count = idx; }
        cJSON_Delete(arr);
    }
}

/* ---------------- MQTT events ---------------- */

static void mqtt_event_handler(void *args, esp_event_base_t base, int32_t event_id, void *data)
{
    (void)args; (void)base;
    esp_mqtt_event_handle_t ev = data;
    switch (ev->event_id) {
    case MQTT_EVENT_CONNECTED: {
        mqtt_connected = true;
        char topic[224];
        snprintf(topic, sizeof(topic), MQTT_TOPIC_GW_OTA_FMT, cfg.estate, cfg.house, cfg.gw_id);
        /* retained LWT status handled by broker; publish online retained */
        char st[128];
        snprintf(st, sizeof(st), MQTT_TOPIC_STATUS_FMT, cfg.estate, cfg.house, cfg.gw_id);
        mqtt_pub(st, "online", 1, true);
        esp_mqtt_client_subscribe(mqtt_client, topic, 1);
        snprintf(topic, sizeof(topic), MQTT_TOPIC_GW_SCHED_FMT, cfg.estate, cfg.house, cfg.gw_id);
        esp_mqtt_client_subscribe(mqtt_client, topic, 1);
        /* wildcard cmd + device ota topics */
        char pat[224];
        snprintf(pat, sizeof(pat), "estate/%s/house/%s/+/+/cmd", cfg.estate, cfg.house);
        esp_mqtt_client_subscribe(mqtt_client, pat, 1);
        snprintf(pat, sizeof(pat), "estate/%s/house/%s/+/+/ota", cfg.estate, cfg.house);
        esp_mqtt_client_subscribe(mqtt_client, pat, 1);
        break;
    }
    case MQTT_EVENT_DISCONNECTED:
        mqtt_connected = false;
        break;
    case MQTT_EVENT_DATA: {
        static char buf[4096];
        static int received;
        if (ev->current_data_offset == 0) received = 0;
        int chunk = ev->data_len - ev->current_data_offset;
        if (received + chunk < (int)sizeof(buf)) {
            memcpy(buf + received, ev->data + ev->current_data_offset, chunk);
            received += chunk;
        }
        if (ev->current_data_offset + ev->data_len >= ev->total_data_len) {
            buf[received] = 0;
            char topic[256];
            snprintf(topic, sizeof(topic), "%.*s", (int)ev->topic_len, ev->topic);
            if (strstr(topic, "/gateway/") && strstr(topic, "/ota")) {
                handle_gw_ota(buf);
            } else if (strstr(topic, "/schedule")) {
                sched_upsert(buf);
            } else if (strstr(topic, "/ota")) {
                /* device ota: estate/{e}/house/{h}/{type}/{dev}/ota */
                char tcopy[256];
                snprintf(tcopy, sizeof(tcopy), "%s", topic);
                char *seg[8]; int nseg = 0; char *save = NULL;
                for (char *tok = strtok_r(tcopy, "/", &save); tok && nseg < 8; tok = strtok_r(NULL, "/", &save)) seg[nseg++] = tok;
                if (nseg == 7) {
                    node_slot_t *node = find_node(seg[5], seg[4]);
                    cJSON *r = cJSON_Parse(buf);
                    const char *url = r ? cJSON_GetStringValue(cJSON_GetObjectItem(r, "url")) : NULL;
                    const char *sha = r ? cJSON_GetStringValue(cJSON_GetObjectItem(r, "sha256")) : NULL;
                    if (node && url) stream_to_node(node, url, sha ? sha : "");
                    else pub_status_to(topic, "failed", "node ota target/url missing");
                    if (r) cJSON_Delete(r);
                }
            } else {
                handle_mqtt_cmd(topic, buf);
            }
            received = 0;
        }
        break;
    }
    default:
        break;
    }
}

/* ---------------- BLE: peripheral (provisioning + phone proxy) ---------------- */

static int peripheral_access(uint16_t conn, uint16_t attr, struct ble_gatt_access_ctxt *ctxt, void *arg)
{
    (void)conn; (void)attr; (void)arg;
    if (ctxt->op != BLE_GATT_ACCESS_OP_WRITE_CHR) return BLE_ATT_ERR_UNLIKELY;
    uint16_t len = OS_MBUF_PKTLEN(ctxt->om);
    char *buf = malloc(len + 1);
    if (!buf) return BLE_ATT_ERR_INSUFFICIENT_RES;
    os_mbuf_copydata(ctxt->om, 0, len, buf);
    buf[len] = 0;
    uint16_t uuid16 = ble_uuid_u16(ctxt->chr->uuid);
    if (uuid16 == BLE_PROV_CHR_UUID16) {
        cJSON *r = cJSON_Parse(buf);
        if (r) {
            const char *v;
            if ((v = cJSON_GetStringValue(cJSON_GetObjectItem(r, "ssid")))) snprintf(cfg.ssid, sizeof(cfg.ssid), "%s", v);
            if ((v = cJSON_GetStringValue(cJSON_GetObjectItem(r, "pass")))) snprintf(cfg.pass, sizeof(cfg.pass), "%s", v);
            if ((v = cJSON_GetStringValue(cJSON_GetObjectItem(r, "mqtt_host")))) snprintf(cfg.mqtt_host, sizeof(cfg.mqtt_host), "%s", v);
            cJSON *p = cJSON_GetObjectItem(r, "mqtt_port");
            if (cJSON_IsNumber(p)) cfg.mqtt_port = (int)p->valuedouble;
            if ((v = cJSON_GetStringValue(cJSON_GetObjectItem(r, "mqtt_user")))) snprintf(cfg.mqtt_user, sizeof(cfg.mqtt_user), "%s", v);
            if ((v = cJSON_GetStringValue(cJSON_GetObjectItem(r, "mqtt_pass")))) snprintf(cfg.mqtt_pass, sizeof(cfg.mqtt_pass), "%s", v);
            if ((v = cJSON_GetStringValue(cJSON_GetObjectItem(r, "estate_id")))) snprintf(cfg.estate, sizeof(cfg.estate), "%s", v);
            if ((v = cJSON_GetStringValue(cJSON_GetObjectItem(r, "house_id")))) snprintf(cfg.house, sizeof(cfg.house), "%s", v);
            if ((v = cJSON_GetStringValue(cJSON_GetObjectItem(r, "gw_id")))) snprintf(cfg.gw_id, sizeof(cfg.gw_id), "%s", v);
            cJSON_Delete(r);
            cfg_save();
            ESP_LOGI(TAG, "provisioning saved, rebooting");
            free(buf);
            vTaskDelay(pdMS_TO_TICKS(500));
            esp_restart();
        }
    } else if (uuid16 == BLE_CHR_CMD_UUID16) {
        /* phone local control: {"dev_id":"...","type":"...","action":"SET",...} */
        cJSON *r = cJSON_Parse(buf);
        if (r) {
            const char *dev = cJSON_GetStringValue(cJSON_GetObjectItem(r, "dev_id"));
            const char *type = cJSON_GetStringValue(cJSON_GetObjectItem(r, "type"));
            node_slot_t *node = find_node(dev, type);
            if (node) forward_cmd_json(node, buf);
            cJSON_Delete(r);
        }
    }
    free(buf);
    return 0;
}

static const struct ble_gatt_svc_def gatt_svcs[] = {
    {
        .type = BLE_GATT_SVC_TYPE_PRIMARY,
        .uuid = BLE_UUID16_DECLARE(BLE_PROV_SVC_UUID16),
        .characteristics = (struct ble_gatt_chr_def[]){
            {.uuid = BLE_UUID16_DECLARE(BLE_PROV_CHR_UUID16), .access_cb = peripheral_access,
             .flags = BLE_GATT_CHR_PROP_WRITE | BLE_GATT_CHR_PROP_WRITE_NO_RSP},
            {0},
        },
    },
    {
        .type = BLE_GATT_SVC_TYPE_PRIMARY,
        .uuid = BLE_UUID16_DECLARE(BLE_SVC_UUID16),
        .characteristics = (struct ble_gatt_chr_def[]){
            {.uuid = BLE_UUID16_DECLARE(BLE_CHR_CMD_UUID16), .access_cb = peripheral_access,
             .flags = BLE_GATT_CHR_PROP_WRITE | BLE_GATT_CHR_PROP_WRITE_NO_RSP},
            {.uuid = BLE_UUID16_DECLARE(BLE_CHR_STATE_UUID16),
             .flags = BLE_GATT_CHR_PROP_NOTIFY, .val_handle = &proxy_state_vh},
            {0},
        },
    },
    {0},
};

/* ---------------- BLE: central to nodes ---------------- */

static void adv_start_peripheral(void);
static void scan_start(void);

static int ident_read_cb(uint16_t conn_handle, uint16_t attr_handle, const struct ble_gatt_error *error, struct os_mbuf *om, void *arg);

static int chr_disc_cb(uint16_t conn_handle, const struct ble_gatt_error *error, const struct ble_gatt_chr *chr, void *arg)
{
    node_slot_t *slot = arg;
    if (error->status != 0 || !chr) return error->status;
    uint16_t u = ble_uuid_u16(chr->uuid);
    if (u == BLE_CHR_CMD_UUID16) slot->cmd_vh = chr->val_handle;
    if (u == BLE_CHR_STATE_UUID16) slot->state_vh = chr->val_handle;
    if (u == BLE_CHR_OTA_UUID16) slot->ota_vh = chr->val_handle;
    if (u == BLE_CHR_IDENT_UUID16) {
        slot->ident_vh = chr->val_handle;
        ble_gattc_read(conn_handle, chr->val_handle, ident_read_cb, slot);
    }
    return 0;
}

static int dsc_cb(uint16_t conn_handle, const struct ble_gatt_error *error, uint16_t chr_val_handle, const struct ble_gatt_dsc *dsc, void *arg)
{
    (void)arg; (void)chr_val_handle;
    if (error->status != 0 || !dsc) return error->status;
    static const uint8_t enable[2] = {0x01, 0x00};
    ble_gattc_write_flat(conn_handle, dsc->handle, enable, sizeof(enable));
    return 0;
}

static int ident_read_cb(uint16_t conn_handle, uint16_t attr_handle, const struct ble_gatt_error *error, struct os_mbuf *om, void *arg)
{
    (void)conn_handle; (void)attr_handle;
    node_slot_t *slot = arg;
    if (error->status != 0 || !om) return 0;
    char buf[256];
    int len = OS_MBUF_PKTLEN(om);
    if (len >= (int)sizeof(buf)) len = sizeof(buf) - 1;
    os_mbuf_copydata(om, 0, len, buf);
    buf[len] = 0;
    cJSON *r = cJSON_Parse(buf);
    if (r) {
        const char *d = cJSON_GetStringValue(cJSON_GetObjectItem(r, "dev_id"));
        const char *t = cJSON_GetStringValue(cJSON_GetObjectItem(r, "type"));
        if (d) snprintf(slot->dev_id, sizeof(slot->dev_id), "%s", d);
        if (t) snprintf(slot->type, sizeof(slot->type), "%s", t);
        cJSON_Delete(r);
    }
    ESP_LOGI(TAG, "node bound id=%s type=%s", slot->dev_id, slot->type);
    /* subscribe to state notifications via CCCD */
    ble_uuid16_t cccd = BLE_UUID16_INIT(BLE_GATT_DSC_CLT_CFG_UUID16);
    ble_gattc_disc_desc_by_uuid(slot->conn_handle, slot->state_vh, slot->state_vh + 16, &cccd, dsc_cb, slot);
    return 0;
}

static int svc_cb(uint16_t conn_handle, const struct ble_gatt_error *error, const struct ble_gatt_svc *svc, void *arg)
{
    (void)conn_handle;
    node_slot_t *slot = arg;
    if (error->status != 0 || !svc) return error->status;
    ble_uuid16_t cu = BLE_UUID16_INIT(BLE_CHR_CMD_UUID16);
    ble_gattc_disc_chr_by_uuid(conn_handle, svc->start_handle, svc->end_handle, &cu, chr_disc_cb, slot);
    ble_uuid16_t iu = BLE_UUID16_INIT(BLE_CHR_IDENT_UUID16);
    ble_gattc_disc_chr_by_uuid(conn_handle, svc->start_handle, svc->end_handle, &iu, chr_disc_cb, slot);
    ble_uuid16_t ou = BLE_UUID16_INIT(BLE_CHR_OTA_UUID16);
    ble_gattc_disc_chr_by_uuid(conn_handle, svc->start_handle, svc->end_handle, &ou, chr_disc_cb, slot);
    return 0;
}

static int gap_event(struct ble_gap_event *event, void *arg)
{
    (void)arg;
    node_slot_t *slot;
    switch (event->type) {
    case BLE_GAP_EVENT_DISC: {
        /* filter advertising for our service uuid */
        struct ble_hs_adv_fields fields;
        if (ble_hs_adv_parse_fields(&fields, event->disc.data, event->disc.length_data) == 0) {
            bool ours = false;
            for (int i = 0; i < fields.num_uuids16; i++)
                if (fields.uuids16[i].value == BLE_SVC_UUID16) ours = true;
            if (ours && free_slot() != NULL) {
                struct ble_gap_conn_params cp = {0};
                cp.scan_itvl = 0x60; cp.scan_window = 0x30;
                cp.itvl_min = 0x18; cp.itvl_max = 0x28;
                cp.latency = 0; cp.supervision_timeout = 400;
                slot = free_slot();
                if (slot) {
                    slot->used = true;
                    slot->conn_handle = BLE_HS_CONN_HANDLE_NONE;
                    slot->dev_id[0] = 0;
                    ble_gap_connect(event->disc.addr_type, &event->disc.addr, 10000, &cp, gap_event, slot);
                }
            }
        }
        break;
    }
    case BLE_GAP_EVENT_CONNECT:
        slot = arg;
        if (event->connect.status == 0 && slot) {
            slot->conn_handle = event->connect.conn_handle;
            ble_uuid16_t su = BLE_UUID16_INIT(BLE_SVC_UUID16);
            ble_gattc_disc_svc_by_uuid(event->connect.conn_handle, &su, svc_cb, slot);
        } else {
            if (slot) { memset(slot, 0, sizeof(*slot)); }
            scan_start();
        }
        break;
    case BLE_GAP_EVENT_DISCOVERY_COMPLETE:
        scan_start();
        break;
    case BLE_GAP_EVENT_DISCONNECT:
        slot = find_node_by_conn(event->disconnect.conn.conn_handle);
        if (slot) {
            memset(slot, 0, sizeof(*slot)); /* rebind via identity read on reconnect */
        }
        scan_start();
        adv_start_peripheral();
        break;
    case BLE_GAP_EVENT_NOTIFY_RX: {
        slot = find_node_by_conn(event->notify_rx.conn_handle);
        if (!slot) break;
        uint16_t len = OS_MBUF_PKTLEN(event->notify_rx.om);
        char *buf = malloc(len + 1);
        if (!buf) break;
        os_mbuf_copydata(event->notify_rx.om, 0, len, buf);
        buf[len] = 0;
        cJSON *r = cJSON_Parse(buf);
        if (r) {
            const char *kind = cJSON_GetStringValue(cJSON_GetObjectItem(r, "kind"));
            char topic[224];
            if (kind && strcmp(kind, "state") == 0) {
                cJSON *st = cJSON_GetObjectItem(r, "state");
                char *s = st ? cJSON_PrintUnformatted(st) : NULL;
                if (s) {
                    snprintf(topic, sizeof(topic), MQTT_TOPIC_STATE_FMT, cfg.estate, cfg.house, slot->type, slot->dev_id);
                    mqtt_pub(topic, s, 1, true); /* state retained */
                    free(s);
                }
            } else if (kind && strcmp(kind, "ack") == 0) {
                char *s = cJSON_PrintUnformatted(r);
                /* strip kind before backend (backend expects request_id/result/reason) */
                cJSON *ack = cJSON_CreateObject();
                const char *rq = cJSON_GetStringValue(cJSON_GetObjectItem(r, "request_id"));
                const char *res = cJSON_GetStringValue(cJSON_GetObjectItem(r, "result"));
                const char *rea = cJSON_GetStringValue(cJSON_GetObjectItem(r, "reason"));
                if (rq) cJSON_AddStringToObject(ack, "request_id", rq);
                if (res) cJSON_AddStringToObject(ack, "result", res);
                if (rea) cJSON_AddStringToObject(ack, "reason", rea);
                char *as = cJSON_PrintUnformatted(ack);
                if (as) {
                    snprintf(topic, sizeof(topic), MQTT_TOPIC_ACK_FMT, cfg.estate, cfg.house, slot->type, slot->dev_id);
                    mqtt_pub(topic, as, 1, false);
                    free(as);
                }
                cJSON_Delete(ack);
                if (s) free(s);
            } else if (kind && strcmp(kind, "ota_ack") == 0) {
                const char *status = cJSON_GetStringValue(cJSON_GetObjectItem(r, "status"));
                const char *err = cJSON_GetStringValue(cJSON_GetObjectItem(r, "error"));
                snprintf(topic, sizeof(topic), MQTT_TOPIC_GW_OTA_FMT, cfg.estate, cfg.house, cfg.gw_id);
                pub_status_to(topic, status ? status : "failed", err);
            }
            cJSON_Delete(r);
        }
        /* mirror to phone proxy subscribers (local control UI) */
        if (proxy_state_vh) {
            struct os_mbuf *om = ble_hs_mbuf_from_flat(buf, len);
            if (om) ble_gatts_notify_custom(BLE_HS_CONN_HANDLE_NONE, proxy_state_vh, om);
        }
        free(buf);
        break;
    }
    }
    return 0;
}

static void scan_start(void)
{
    if (cfg.ssid[0] == 0) return; /* provisioning mode: no central scan */
    struct ble_gap_disc_params p = {0};
    p.passive = 1;
    p.filter_policy = 0;
    p.limited = 0;
    p.itvl = 0x10;
    p.window = 0x10;
    ble_gap_disc(BLE_ADDR_TYPE_PUBLIC, BLE_HOST_AUTO, &p, gap_event, NULL);
}

static void adv_start_peripheral(void)
{
    uint8_t addr_type;
    ble_hs_id_infer_auto(0, &addr_type);
    char name[24];
    snprintf(name, sizeof(name), "SHGW-%s", cfg.gw_id);
    ble_svc_gap_device_name_set(name);
    struct ble_hs_adv_fields f = {0};
    f.flags = BLE_HS_ADV_F_DISC_GEN | BLE_HS_ADV_F_BREDR_UNSUP;
    ble_uuid16_t uuids[2] = {BLE_UUID16_INIT(BLE_SVC_UUID16), BLE_UUID16_INIT(BLE_PROV_SVC_UUID16)};
    f.uuids16 = uuids;
    f.num_uuids16 = 2;
    f.uuids16_is_complete = 1;
    f.name = (uint8_t *)name;
    f.name_len = strlen(name);
    ble_gap_adv_set_fields(&f);
    struct ble_gap_adv_params p = {0};
    p.conn_mode = BLE_GAP_CONN_MODE_UND;
    p.disc_mode = BLE_GAP_DISC_MODE_GEN;
    ble_gap_adv_start(addr_type, NULL, BLE_HOST_AUTO, &p, gap_event, NULL);
}

static void on_sync(void)
{
    ble_hs_id_infer_auto(0, &own_addr_type);
    adv_start_peripheral();
    scan_start();
}

static void host_task(void *param)
{
    (void)param;
    nimble_port_run();
}

/* ---------------- WiFi / SNTP / MQTT ---------------- */

static void wifi_event_handler(void *arg, esp_event_base_t base, int32_t id, void *data)
{
    (void)arg; (void)base; (void)data;
    if (id == WIFI_EVENT_STA_START) {
        esp_wifi_connect();
    } else if (id == WIFI_EVENT_STA_DISCONNECTED) {
        xEventGroupClearBits(wifi_events, WIFI_CONNECTED_BIT);
        esp_wifi_connect();
    } else if (id == IP_EVENT_STA_GOT_IP) {
        xEventGroupSetBits(wifi_events, WIFI_CONNECTED_BIT);
    }
}

static void start_mqtt(void)
{
    char uri[128];
    snprintf(uri, sizeof(uri), "ssl://%s:%d", cfg.mqtt_host, cfg.mqtt_port);
    char lwt_topic[192];
    snprintf(lwt_topic, sizeof(lwt_topic), MQTT_TOPIC_STATUS_FMT, cfg.estate, cfg.house, cfg.gw_id);
    static esp_mqtt_lwt_config_t lwt = {0};
    snprintf(lwt.topic, sizeof(lwt.topic), "%s", lwt_topic);
    lwt.msg = "offline";
    lwt.msg_len = 7;
    lwt.qos = 1;
    lwt.retain = 1;
    const esp_mqtt_client_config_t mcfg = {
        .broker.address.uri = uri,
        .credentials.client_id = cfg.gw_id,
        .credentials.username = cfg.mqtt_user,
        .credentials.password = cfg.mqtt_pass,
        .session.keepalive = 30,
        .network.disable_auto_reconnect = false,
        .broker.verification.crt_bundle_attach = esp_crt_bundle_attach,
        .broker.lwt = &lwt,
    };
    mqtt_client = esp_mqtt_client_init(&mcfg);
    esp_mqtt_client_register_event(mqtt_client, ESP_EVENT_ANY_ID, mqtt_event_handler, NULL);
    esp_mqtt_client_start(mqtt_client);
}

/* ---------------- boot confirm (rollback) ---------------- */

static void boot_confirm_task(void *arg)
{
    (void)arg;
    const esp_partition_t *running = esp_ota_get_running_partition();
    esp_ota_img_states_t st;
    if (esp_ota_get_state_partition(running, &st) == ESP_OK && st == ESP_OTA_IMG_PENDING_VERIFY) {
        for (int i = 0; i < 120; i++) { /* up to 60 s to reach broker */
            if (mqtt_connected) {
                esp_ota_mark_app_valid_cancel_rollback();
                ESP_LOGI(TAG, "ota confirmed valid after broker connect");
                vTaskDelete(NULL);
                return;
            }
            vTaskDelay(pdMS_TO_TICKS(500));
        }
        ESP_LOGE(TAG, "no broker in 60 s, rolling back");
        esp_ota_mark_app_invalid_rollback_and_reboot();
    }
    vTaskDelete(NULL);
}

void app_main(void)
{
    ESP_ERROR_CHECK(nvs_flash_init());
    cfg_load();
    esp_task_wdt_config_t wdt = {.timeout_ms = 30000, .idle_core_mask = 0, .trigger_panic = false};
    esp_task_wdt_init(&wdt);
    esp_task_wdt_add(NULL);

    nimble_port_init();
    ble_svc_gap_init();
    ble_svc_gatt_init();
    ble_hs_cfg.sync_cb = on_sync;
    ble_gatts_count_cfg(gatt_svcs);
    ble_gatts_add_svcs(gatt_svcs);
    nimble_port_freertos_init(host_task);

    if (cfg.ssid[0] == 0) {
        ESP_LOGW(TAG, "no Wi-Fi config: BLE provisioning mode (advertising SHGW-*)");
        while (1) {
            esp_task_wdt_reset();
            vTaskDelay(pdMS_TO_TICKS(1000));
        }
    }

    wifi_events = xEventGroupCreate();
    ESP_ERROR_CHECK(esp_netif_init());
    ESP_ERROR_CHECK(esp_event_loop_create_default());
    esp_netif_create_default_wifi_sta();
    wifi_init_config_t wcfg = WIFI_INIT_CONFIG_DEFAULT();
    ESP_ERROR_CHECK(esp_wifi_init(&wcfg));
    ESP_ERROR_CHECK(esp_event_handler_instance_register(WIFI_EVENT, ESP_EVENT_ANY_ID, wifi_event_handler, NULL, NULL));
    ESP_ERROR_CHECK(esp_event_handler_instance_register(IP_EVENT, IP_EVENT_STA_GOT_IP, wifi_event_handler, NULL, NULL));
    wifi_config_t wc = {0};
    snprintf((char *)wc.sta.ssid, sizeof(wc.sta.ssid), "%s", cfg.ssid);
    snprintf((char *)wc.sta.password, sizeof(wc.sta.password), "%s", cfg.pass);
    ESP_ERROR_CHECK(esp_wifi_set_mode(WIFI_MODE_STA));
    ESP_ERROR_CHECK(esp_wifi_set_config(WIFI_IF_STA, &wc));
    ESP_ERROR_CHECK(esp_wifi_start());

    xEventGroupWaitBits(wifi_events, WIFI_CONNECTED_BIT, pdFALSE, pdTRUE, pdMS_TO_TICKS(30000));

    esp_sntp_config_t sntp = ESP_NETIF_SNTP_DEFAULT_CONFIG("pool.ntp.org");
    esp_netif_sntp_init(&sntp);

    start_mqtt();
    xTaskCreate(boot_confirm_task, "ota_confirm", 4096, NULL, 5, NULL);
    xTaskCreate(scheduler_task, "scheduler", 8192, NULL, 5, NULL);
    ESP_LOGI(TAG, "gateway ready estate=%s house=%s gw=%s", cfg.estate, cfg.house, cfg.gw_id);
    while (1) {
        esp_task_wdt_reset();
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}
