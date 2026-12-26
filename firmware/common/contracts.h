#pragma once
// Shared BLE/MQTT contract between gateway, node, simulator and Android app.
// Keep UUIDs and JSON keys in sync with tools/simulator/simulator.py and android app.

// BLE service for node commands/state (gateway is central, node is peripheral).
#define BLE_SVC_UUID16        0xFF00
#define BLE_CHR_CMD_UUID16    0xFF01  // write: command JSON (MQTT cmd payload)
#define BLE_CHR_STATE_UUID16  0xFF02  // notify: {"kind":"state"|"ack"|"ota_ack", ...}
#define BLE_CHR_OTA_UUID16    0xFF03  // write: seq byte + chunk, or JSON {"end":true}
#define BLE_CHR_IDENT_UUID16  0xFF04  // read: {"dev_id":"...","type":"ac|tv|light|gate"}

// BLE provisioning service on the gateway (phone writes config JSON, gateway reboots).
#define BLE_PROV_SVC_UUID16   0xFF10
#define BLE_PROV_CHR_UUID16   0xFF11  // write: {"ssid","pass","mqtt_host","mqtt_port","mqtt_user","mqtt_pass","estate_id","house_id","gw_id"}

// Node OTA chunk payload max (BLE ATT value minus seq byte is handled by stack MTU).
#define NODE_OTA_CHUNK_MAX    180

// MQTT topics (PRD §4). Base: estate/{estate_id}/house/{house_id}
#define MQTT_TOPIC_STATUS_FMT   "estate/%s/house/%s/gateway/%s/status"
#define MQTT_TOPIC_GW_OTA_FMT   "estate/%s/house/%s/gateway/%s/ota"
#define MQTT_TOPIC_GW_SCHED_FMT "estate/%s/house/%s/gateway/%s/schedule"
#define MQTT_TOPIC_CMD_FMT      "estate/%s/house/%s/+/%s/cmd"
#define MQTT_TOPIC_DEV_OTA_FMT  "estate/%s/house/%s/+/%s/ota"
#define MQTT_TOPIC_STATE_FMT    "estate/%s/house/%s/%s/%s/state"
#define MQTT_TOPIC_ACK_FMT      "estate/%s/house/%s/%s/%s/ack"
