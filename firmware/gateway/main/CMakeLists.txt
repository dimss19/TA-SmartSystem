idf_component_register(SRCS "main.c"
                       INCLUDE_DIRS "."
                       REQUIRES common nvs_flash esp_wifi esp_netif esp_event esp_mqtt esp_http_client esp_https_ota mbedtls json bt esp_timer esp_system app_update)
