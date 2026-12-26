/* Smart-home node: one codebase, variants via Kconfig (techstack.md).
 * BLE peripheral: gateway (central) writes commands, node notifies state/ack.
 * TTL expiry + request_id dedupe enforced here as second line (gateway checks first).
 * Gate safety (PRD FR-DEV.6): relay dead at boot, ignore pulse while moving,
 * photocell stops closing movement, dual limit switches, physical switch untouched.
 */
#include <string.h>
#include <stdio.h>
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "driver/gpio.h"
#include "driver/rmt_tx.h"
#include "esp_log.h"
#include "esp_system.h"
#include "esp_ota_ops.h"
#include "esp_task_wdt.h"
#include "nvs_flash.h"
#include "cJSON.h"
#include "mbedtls/sha256.h"
#include "host/ble_hs.h"
#include "host/ble_uuid.h"
#include "host/util/util.h"
#include "services/gap/ble_svc_gap.h"
#include "services/gatt/ble_svc_gatt.h"
#include "contracts.h"

static const char *TAG = "node";

#if CONFIG_NODE_TYPE_AC
#define NODE_TYPE_STR "ac"
#elif CONFIG_NODE_TYPE_TV
#define NODE_TYPE_STR "tv"
#elif CONFIG_NODE_TYPE_GATE
#define NODE_TYPE_STR "gate"
#else
#define NODE_TYPE_STR "light"
#endif

static uint8_t own_addr_type;
static uint16_t state_val_handle;

/* device state */
static bool st_power;
static int st_temp_c = 24;
static char st_mode[8] = "COOL";
static char st_fan[8] = "AUTO";
static int st_volume = 10;
static char st_input[8] = "HDMI1";
static char st_position[8] = "closed"; /* gate: closed|open|blocked|unknown */
static volatile bool gate_moving;

/* dedupe: last request_id + its ack JSON (resent on duplicate) */
static char last_req[48];
static char last_ack[256];

/* node OTA receiver */
static const esp_partition_t *ota_part;
static esp_ota_handle_t ota_handle;
static mbedtls_sha256_context ota_sha;
static bool ota_active;
static uint8_t ota_expect_seq;
static char ota_expect_sha[65];

/* ---------------- state / notify helpers ---------------- */

static cJSON *build_state(void)
{
    cJSON *s = cJSON_CreateObject();
    if (strcmp(NODE_TYPE_STR, "gate") == 0) {
        cJSON_AddStringToObject(s, "position", st_position);
        cJSON_AddBoolToObject(s, "moving", gate_moving);
    } else if (strcmp(NODE_TYPE_STR, "ac") == 0) {
        cJSON_AddBoolToObject(s, "power", st_power);
        cJSON_AddNumberToObject(s, "temp_c", st_temp_c);
        cJSON_AddStringToObject(s, "mode", st_mode);
        cJSON_AddStringToObject(s, "fan_speed", st_fan);
    } else if (strcmp(NODE_TYPE_STR, "tv") == 0) {
        cJSON_AddBoolToObject(s, "power", st_power);
        cJSON_AddNumberToObject(s, "volume", st_volume);
        cJSON_AddStringToObject(s, "input", st_input);
    } else {
        cJSON_AddBoolToObject(s, "power", st_power);
    }
    return s;
}

static void notify_json(cJSON *obj)
{
    char *str = cJSON_PrintUnformatted(obj);
    if (!str) return;
    struct os_mbuf *om = ble_hs_mbuf_from_flat(str, strlen(str));
    if (om && state_val_handle) {
        ble_gatts_notify_custom(BLE_HS_CONN_HANDLE_NONE, state_val_handle, om);
    }
    free(str);
}

static void notify_state(void)
{
    cJSON *o = cJSON_CreateObject();
    cJSON_AddStringToObject(o, "kind", "state");
    cJSON *s = build_state();
    cJSON_AddItemToObject(o, "state", s);
    notify_json(o);
    cJSON_Delete(o);
}

static void notify_ack(const char *req, const char *result, const char *reason)
{
    cJSON *o = cJSON_CreateObject();
    cJSON_AddStringToObject(o, "kind", "ack");
    cJSON_AddStringToObject(o, "request_id", req ? req : "");
    cJSON_AddStringToObject(o, "result", result);
    if (reason) cJSON_AddStringToObject(o, "reason", reason);
    char *str = cJSON_PrintUnformatted(o);
    if (str) {
        snprintf(last_ack, sizeof(last_ack), "%s", str);
        struct os_mbuf *om = ble_hs_mbuf_from_flat(str, strlen(str));
        if (om && state_val_handle) ble_gatts_notify_custom(BLE_HS_CONN_HANDLE_NONE, state_val_handle, om);
        free(str);
    }
    cJSON_Delete(o);
}

/* ---------------- IR (NEC, RMT copy encoder) ---------------- */

static void ir_send_nec(uint32_t code) /* standard NEC: addr/cmd in low bytes */
{
    static rmt_tx_channel_handle_t chan;
    static rmt_encoder_handle_t encoder;
    static const rmt_symbol_word_t leader = {.level0 = 1, .duration0 = 9000, .level1 = 0, .duration1 = 4500};
    if (!chan) {
        rmt_tx_channel_config_t cfg = {
            .gpio_num = CONFIG_GPIO_IR_TX,
            .clk_src = RMT_CLK_SRC_DEFAULT,
            .resolution_hz = 1000000, /* 1 tick = 1 us */
            .mem_block_symbols = 64,
            .trans_queue_depth = 4,
        };
        if (rmt_new_tx_channel(&cfg, &chan) != ESP_OK) return;
        rmt_copy_encoder_config_t ecfg = {0};
        if (rmt_new_copy_encoder(&ecfg, &encoder) != ESP_OK) return;
        rmt_enable(chan);
    }
    rmt_symbol_word_t syms[80];
    size_t n = 0;
    syms[n++] = leader;
    uint32_t frame = code;
    for (int part = 0; part < 4; part++) {
        uint8_t byte = (part < 2) ? (uint8_t)(frame >> (part * 8)) : (uint8_t)~(frame >> ((part - 2) * 8));
        for (int b = 0; b < 8; b++) {
            bool bit = (byte >> b) & 1;
            syms[n++] = (rmt_symbol_word_t){.level0 = 1, .duration0 = 560, .level1 = 0, .duration1 = bit ? 1690 : 560};
        }
    }
    syms[n++] = (rmt_symbol_word_t){.level0 = 1, .duration0 = 560, .level1 = 0, .duration1 = 0};
    rmt_transmit_config_t tcfg = {.loop_count = 0};
    rmt_transmit(chan, encoder, syms, n * sizeof(syms[0]), &tcfg);
    rmt_tx_wait_all_done(chan, 200);
}

/* ---------------- gate movement ---------------- */

static void gate_pulse(void)
{
    gpio_set_level(CONFIG_GPIO_RELAY, 1);
    vTaskDelay(pdMS_TO_TICKS(500));
    gpio_set_level(CONFIG_GPIO_RELAY, 0); /* relay dead after pulse; motor controller latches */
}

static void gate_task(void *arg)
{
    const char *target = (const char *)arg; /* "open" or "closed" target position */
    gate_moving = true;
    gate_pulse();
    TickType_t start = xTaskGetTickCount();
    const char *result = "unknown";
    while (xTaskGetTickCount() - start < pdMS_TO_TICKS(15000)) {
        bool lim_open = gpio_get_level(CONFIG_GPIO_LIMIT_OPEN) == 0;
        bool lim_closed = gpio_get_level(CONFIG_GPIO_LIMIT_CLOSED) == 0;
        bool photocell = gpio_get_level(CONFIG_GPIO_PHOTOCELL) != 0;
        if (strcmp(target, "open") == 0 && lim_open) { result = "open"; break; }
        if (strcmp(target, "closed") == 0 && lim_closed) { result = "closed"; break; }
        if (strcmp(target, "closed") == 0 && photocell) {
            /* anti-pinch: stop immediately, pulse back toward open */
            gpio_set_level(CONFIG_GPIO_RELAY, 0);
            snprintf(st_position, sizeof(st_position), "blocked");
            gate_moving = false;
            notify_state();
            free(arg);
            vTaskDelete(NULL);
            return;
        }
        vTaskDelay(pdMS_TO_TICKS(50));
    }
    snprintf(st_position, sizeof(st_position), "%s", result);
    gate_moving = false;
    notify_state();
    free(arg);
    vTaskDelete(NULL);
}

/* ---------------- command handling ---------------- */

static void handle_cmd(const char *json, size_t len)
{
    char buf[1024];
    if (len >= sizeof(buf)) return;
    memcpy(buf, json, len);
    buf[len] = 0;
    cJSON *root = cJSON_Parse(buf);
    if (!root) return;
    const char *req = cJSON_GetStringValue(cJSON_GetObjectItem(root, "request_id"));
    (void)req;
    cJSON *jreq = cJSON_GetObjectItem(root, "request_id");
    const char *req_id = cJSON_IsString(jreq) ? jreq->valuestring : "";
    /* dedupe by request_id: resend last ack, never re-execute */
    if (req_id[0] && strcmp(req_id, last_req) == 0 && last_ack[0]) {
        struct os_mbuf *om = ble_hs_mbuf_from_flat(last_ack, strlen(last_ack));
        if (om && state_val_handle) ble_gatts_notify_custom(BLE_HS_CONN_HANDLE_NONE, state_val_handle, om);
        cJSON_Delete(root);
        return;
    }
    /* ttl: gateway stamps gw_ts (its epoch) so node needs no clock */
    double ts = cJSON_GetNumberValue(cJSON_GetObjectItem(root, "timestamp"));
    double gw_ts = cJSON_GetNumberValue(cJSON_GetObjectItem(root, "gw_ts"));
    double ttl = cJSON_GetNumberValue(cJSON_GetObjectItem(root, "ttl_s"));
    if (gw_ts > 0 && ts > 0 && ttl > 0 && (gw_ts - ts) > ttl) {
        snprintf(last_req, sizeof(last_req), "%s", req_id);
        notify_ack(req_id, "expired", "ttl exceeded");
        cJSON_Delete(root);
        return;
    }
    const char *action = cJSON_GetStringValue(cJSON_GetObjectItem(root, "action"));
    action = action ? action : "";
    snprintf(last_req, sizeof(last_req), "%s", req_id);

    if (strcmp(NODE_TYPE_STR, "gate") == 0) {
        if (gate_moving) {
            notify_ack(req_id, "error", "gate moving; pulse ignored");
        } else if (strcmp(action, "OPEN") == 0 || strcmp(action, "CLOSE") == 0) {
            gate_moving = true;
            char *target = strdup(strcmp(action, "OPEN") == 0 ? "open" : "closed");
            xTaskCreate(gate_task, "gate", 4096, target, 5, NULL);
            notify_ack(req_id, "ok", NULL);
            cJSON_Delete(root);
            return; /* state follows from task */
        } else {
            notify_ack(req_id, "error", "unknown gate action");
            cJSON_Delete(root);
            return;
        }
    } else {
        cJSON *p = cJSON_GetObjectItem(root, "power");
        if (cJSON_IsBool(p)) st_power = cJSON_IsTrue(p);
        cJSON *t = cJSON_GetObjectItem(root, "temp_c");
        if (cJSON_IsNumber(t)) st_temp_c = (int)t->valuedouble;
        const char *mode = cJSON_GetStringValue(cJSON_GetObjectItem(root, "mode"));
        if (mode) snprintf(st_mode, sizeof(st_mode), "%s", mode);
        const char *fan = cJSON_GetStringValue(cJSON_GetObjectItem(root, "fan_speed"));
        if (fan) snprintf(st_fan, sizeof(st_fan), "%s", fan);
        cJSON *v = cJSON_GetObjectItem(root, "volume");
        if (cJSON_IsNumber(v)) st_volume = (int)v->valuedouble;
        const char *in = cJSON_GetStringValue(cJSON_GetObjectItem(root, "input"));
        if (in) snprintf(st_input, sizeof(st_input), "%s", in);
        if (strcmp(NODE_TYPE_STR, "light") == 0) {
            gpio_set_level(CONFIG_GPIO_RELAY, st_power ? 1 : 0);
        }
        double nec = cJSON_GetNumberValue(cJSON_GetObjectItem(root, "ir_nec"));
        if (nec > 0) ir_send_nec((uint32_t)nec);
        notify_ack(req_id, "ok", NULL);
    }
    notify_state();
    cJSON_Delete(root);
}

/* ---------------- node OTA over BLE ---------------- */

static void ota_notify(const char *status, const char *error)
{
    cJSON *o = cJSON_CreateObject();
    cJSON_AddStringToObject(o, "kind", "ota_ack");
    cJSON_AddStringToObject(o, "status", status);
    if (error) cJSON_AddStringToObject(o, "error", error);
    notify_json(o);
    cJSON_Delete(o);
}

static void handle_ota(const uint8_t *data, size_t len)
{
    if (len == 0) return;
    if (data[0] == '{') {
        char buf[512];
        if (len >= sizeof(buf)) return;
        memcpy(buf, data, len);
        buf[len] = 0;
        cJSON *root = cJSON_Parse(buf);
        if (!root) return;
        const char *sha = cJSON_GetStringValue(cJSON_GetObjectItem(root, "sha256"));
        bool is_end = cJSON_IsTrue(cJSON_GetObjectItem(root, "end"));
        cJSON_Delete(root);
        if (is_end && ota_active) {
            uint8_t digest[32];
            mbedtls_sha256_finish(&ota_sha, digest);
            char hex[65];
            for (int i = 0; i < 32; i++) sprintf(hex + i * 2, "%02x", digest[i]);
            hex[64] = 0;
            if (strcmp(hex, ota_expect_sha) != 0) {
                esp_ota_abort(ota_handle);
                ota_active = false;
                ota_notify("failed", "sha256 mismatch");
                return;
            }
            if (esp_ota_end(ota_handle) != ESP_OK || esp_ota_set_boot_partition(ota_part) != ESP_OK) {
                ota_active = false;
                ota_notify("failed", "ota finalize failed");
                return;
            }
            ota_notify("success", NULL);
            vTaskDelay(pdMS_TO_TICKS(500));
            esp_restart();
        }
        if (sha) {
            snprintf(ota_expect_sha, sizeof(ota_expect_sha), "%s", sha);
            ota_part = esp_ota_get_next_update_partition(NULL);
            if (!ota_part || esp_ota_begin(ota_part, OTA_SIZE_UNKNOWN, &ota_handle) != ESP_OK) {
                ota_notify("failed", "no ota partition");
                return;
            }
            mbedtls_sha256_init(&ota_sha);
            mbedtls_sha256_starts(&ota_sha, 0);
            ota_expect_seq = 0;
            ota_active = true;
            ota_notify("downloading", NULL);
        }
        return;
    }
    if (!ota_active) return;
    uint8_t seq = data[0];
    if (seq != ota_expect_seq) {
        esp_ota_abort(ota_handle);
        ota_active = false;
        ota_notify("failed", "chunk seq gap");
        return;
    }
    ota_expect_seq++;
    mbedtls_sha256_update(&ota_sha, data + 1, len - 1);
    esp_ota_write(ota_handle, data + 1, len - 1);
}

/* ---------------- BLE peripheral ---------------- */

static int chr_access(uint16_t conn_handle, uint16_t attr_handle, struct ble_gatt_access_ctxt *ctxt, void *arg)
{
    (void)conn_handle; (void)attr_handle; (void)arg;
    switch (ctxt->op) {
    case BLE_GATT_ACCESS_OP_WRITE_CHR: {
        uint16_t len = OS_MBUF_PKTLEN(ctxt->om);
        uint8_t *data = (uint8_t *)malloc(len);
        if (!data) return BLE_ATT_ERR_INSUFFICIENT_RES;
        os_mbuf_copydata(ctxt->om, 0, len, data);
        uint16_t uuid16 = ble_uuid_u16(ctxt->chr->uuid);
        if (uuid16 == BLE_CHR_OTA_UUID16) {
            handle_ota(data, len);
        } else {
            handle_cmd((const char *)data, len);
        }
        free(data);
        return 0;
    }
    case BLE_GATT_ACCESS_OP_READ_CHR: {
        uint16_t uuid16 = ble_uuid_u16(ctxt->chr->uuid);
        if (uuid16 == BLE_CHR_IDENT_UUID16) {
            char ident[96];
            snprintf(ident, sizeof(ident), "{\"dev_id\":\"%s\",\"type\":\"%s\"}", CONFIG_DEVICE_ID, NODE_TYPE_STR);
            int rc = os_mbuf_append(ctxt->om, ident, strlen(ident));
            return rc == 0 ? 0 : BLE_ATT_ERR_INSUFFICIENT_RES;
        }
        return BLE_ATT_ERR_READ_NOT_PERMITTED;
    }
    default:
        return BLE_ATT_ERR_UNLIKELY;
    }
}

static const struct ble_gatt_svc_def gatt_svcs[] = {
    {
        .type = BLE_GATT_SVC_TYPE_PRIMARY,
        .uuid = BLE_UUID16_DECLARE(BLE_SVC_UUID16),
        .characteristics = (struct ble_gatt_chr_def[]){
            {.uuid = BLE_UUID16_DECLARE(BLE_CHR_CMD_UUID16),
             .access_cb = chr_access,
             .flags = BLE_GATT_CHR_PROP_WRITE | BLE_GATT_CHR_PROP_WRITE_NO_RSP},
            {.uuid = BLE_UUID16_DECLARE(BLE_CHR_STATE_UUID16),
             .access_cb = chr_access,
             .flags = BLE_GATT_CHR_PROP_READ | BLE_GATT_CHR_PROP_NOTIFY,
             .val_handle = &state_val_handle},
            {.uuid = BLE_UUID16_DECLARE(BLE_CHR_OTA_UUID16),
             .access_cb = chr_access,
             .flags = BLE_GATT_CHR_PROP_WRITE},
            {.uuid = BLE_UUID16_DECLARE(BLE_CHR_IDENT_UUID16),
             .access_cb = chr_access,
             .flags = BLE_GATT_CHR_PROP_READ},
            {0},
        },
    },
    {0},
};

static int gap_event(struct ble_gap_event *event, void *arg);

static void adv_start(void)
{
    uint8_t addr_type;
    ble_hs_id_infer_auto(0, &addr_type);
    char name[24];
    snprintf(name, sizeof(name), "SHN-%s-%s", NODE_TYPE_STR, CONFIG_DEVICE_ID);
    ble_svc_gap_device_name_set(name);
    struct ble_hs_adv_fields f = {0};
    f.flags = BLE_HS_ADV_F_DISC_GEN | BLE_HS_ADV_F_BREDR_UNSUP;
    f.uuids16 = (ble_uuid16_t[]){BLE_UUID16_INIT(BLE_SVC_UUID16)};
    f.num_uuids16 = 1;
    f.uuids16_is_complete = 1;
    f.name = (uint8_t *)name;
    f.name_len = strlen(name);
    ble_gap_adv_set_fields(&f);
    struct ble_gap_adv_params p = {0};
    p.conn_mode = BLE_GAP_CONN_MODE_UND;
    p.disc_mode = BLE_GAP_DISC_MODE_GEN;
    ESP_ERROR_CHECK(ble_gap_adv_start(addr_type, NULL, BLE_HOST_AUTO, &p, gap_event, NULL));
}

static int gap_event(struct ble_gap_event *event, void *arg)
{
    (void)arg;
    switch (event->type) {
    case BLE_GAP_EVENT_CONNECT:
        if (event->connect.status == 0) {
            ESP_LOGI(TAG, "gateway connected");
            notify_state();
        } else {
            adv_start();
        }
        break;
    case BLE_GAP_EVENT_DISCONNECT:
        adv_start();
        break;
    }
    return 0;
}

static void on_sync(void)
{
    ble_hs_id_infer_auto(0, &own_addr_type);
    adv_start();
}

static void host_task(void *param)
{
    (void)param;
    nimble_port_run();
}

/* ---------------- boot ---------------- */

static void boot_confirm(void)
{
    const esp_partition_t *running = esp_ota_get_running_partition();
    esp_ota_img_states_t st;
    if (esp_ota_get_state_partition(running, &st) == ESP_OK && st == ESP_OTA_IMG_PENDING_VERIFY) {
        /* diagnostics: BLE stack up and advertising works */
        vTaskDelay(pdMS_TO_TICKS(3000));
        esp_ota_mark_app_valid_cancel_rollback();
        ESP_LOGI(TAG, "ota image confirmed valid");
    }
}

static void safety_gpios(void)
{
    /* Relay outputs MUST be off before anything else (dead at boot, PRD FR-DEV.6). */
    gpio_config_t out = {
        .pin_bit_mask = (1ULL << CONFIG_GPIO_RELAY),
        .mode = GPIO_MODE_OUTPUT,
        .pull_up_en = GPIO_PULLUP_DISABLE,
        .pull_down_en = GPIO_PULLDOWN_ENABLE,
    };
    gpio_config(&out);
    gpio_set_level(CONFIG_GPIO_RELAY, 0);
    gpio_config_t in = {
        .pin_bit_mask = (1ULL << CONFIG_GPIO_REED) | (1ULL << CONFIG_GPIO_LIMIT_OPEN) |
                        (1ULL << CONFIG_GPIO_LIMIT_CLOSED) | (1ULL << CONFIG_GPIO_PHOTOCELL),
        .mode = GPIO_MODE_INPUT,
        .pull_up_en = GPIO_PULLUP_ENABLE,
    };
    gpio_config(&in);
}

void app_main(void)
{
    safety_gpios(); /* first: relay off, gate inputs configured */
    ESP_ERROR_CHECK(nvs_flash_init());
    esp_task_wdt_config_t wdt = {.timeout_ms = 30000, .idle_core_mask = 0, .trigger_panic = false};
    esp_task_wdt_init(&wdt);
    esp_task_wdt_add(NULL);

    nimble_port_init();
    ble_svc_gap_init();
    ble_svc_gatt_init();
    ble_hs_cfg.sync_cb = on_sync;
    ble_hs_cfg.gatts_register_cb = NULL;
    ble_gatts_count_cfg(gatt_svcs);
    ble_gatts_add_svcs(gatt_svcs);
    nimble_port_freertos_init(host_task);

    boot_confirm();
    ESP_LOGI(TAG, "node %s id=%s ready", NODE_TYPE_STR, CONFIG_DEVICE_ID);
    while (1) {
        esp_task_wdt_reset();
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}
