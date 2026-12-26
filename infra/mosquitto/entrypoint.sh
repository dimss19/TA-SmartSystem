#!/bin/sh
set -eu
mkdir -p /mosquitto/data
rm -f /mosquitto/data/passwords.txt
mosquitto_passwd -c -b /mosquitto/data/passwords.txt "$MQTT_BACKEND_USER" "$MQTT_BACKEND_PASS"
mosquitto_passwd -b /mosquitto/data/passwords.txt "$MQTT_SIM1_USER" "$MQTT_SIM1_PASS"
mosquitto_passwd -b /mosquitto/data/passwords.txt "$MQTT_SIM2_USER" "$MQTT_SIM2_PASS"
# mosquitto drops privileges to user mosquitto after start; pwfile must be readable by it.
chmod 644 /mosquitto/data/passwords.txt
chown mosquitto:mosquitto /mosquitto/data/passwords.txt 2>/dev/null || true
exec mosquitto -c /mosquitto/config/mosquitto.conf
