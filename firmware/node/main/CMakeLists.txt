idf_component_register(SRCS "main.c"
                       INCLUDE_DIRS "."
                       REQUIRES common nvs_flash driver mbedtls json bt esp_timer app_update)
