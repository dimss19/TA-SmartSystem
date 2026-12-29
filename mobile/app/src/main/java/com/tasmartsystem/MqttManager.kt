package com.tasmartsystem

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.launch
import com.hivemq.client.mqtt.MqttClient
import com.hivemq.client.mqtt.mqtt3.Mqtt3AsyncClient
import com.hivemq.client.mqtt.mqtt3.message.connect.connack.Mqtt3ConnAck
import java.nio.charset.StandardCharsets
import java.util.UUID

data class MqttUpdate(val topic: String, val payload: String)

/**
 * Live state/ack subscription for the selected house (PRD §2: app subscribes only, own house only).
 * Commands always go through REST (auth + audit). Falls back to polling in the UI when this fails
 * (e.g. dev broker uses a local CA the phone does not trust yet).
 */
class MqttManager(private val scope: CoroutineScope) {
    private val _updates = MutableSharedFlow<MqttUpdate>(extraBufferCapacity = 64)
    val updates: SharedFlow<MqttUpdate> = _updates

    private var client: Mqtt3AsyncClient? = null
    private var job: Job? = null

    fun connect(host: String, port: Int, useSsl: Boolean, username: String?, password: String?, topics: List<String>) {
        disconnect()
        job = scope.launch(Dispatchers.IO) {
            try {
                val builder = MqttClient.builder()
                    .identifier("android-${UUID.randomUUID()}")
                    .serverHost(host)
                    .serverPort(port)
                    .useMqttVersion3()
                if (useSsl) builder.sslWithDefaultConfig()
                if (!username.isNullOrEmpty()) {
                    val auth = com.hivemq.client.mqtt.mqtt3.message.auth.Mqtt3SimpleAuth.builder()
                        .username(username)
                        .password(password?.toByteArray(StandardCharsets.UTF_8) ?: ByteArray(0))
                        .build()
                    builder.simpleAuth(auth)
                }
                val c = builder.buildAsync()
                client = c
                c.connect().whenComplete { _: Mqtt3ConnAck?, error: Throwable? ->
                    if (error != null) {
                        android.util.Log.w("MqttManager", "connect failed, UI polling fallback: ${error.message}")
                        return@whenComplete
                    }
                    for (t in topics) {
                        c.subscribeWith()
                            .topicFilter(t)
                            .callback { publish ->
                                val buf = publish.payload.orElse(null)
                                val payload = if (buf == null) "" else {
                                    val arr = ByteArray(buf.remaining())
                                    buf.get(arr)
                                    String(arr, StandardCharsets.UTF_8)
                                }
                                _updates.tryEmit(MqttUpdate(publish.topic.toString(), payload))
                            }
                            .send()
                    }
                }
            } catch (e: Exception) {
                android.util.Log.w("MqttManager", "mqtt setup failed: ${e.message}")
            }
        }
    }

    fun disconnect() {
        job?.cancel()
        job = null
        try {
            client?.disconnect()
        } catch (_: Exception) {
        }
        client = null
    }
}
