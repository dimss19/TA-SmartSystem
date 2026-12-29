package com.tasmartsystem

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.util.Log
import androidx.core.app.NotificationCompat
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/**
 * FCM push (device offline, gate open too long, OTA result).
 * Requires google-services.json from the owner Firebase project for real delivery;
 * token registration is best-effort and guarded so the app runs without it.
 */
class PushService : FirebaseMessagingService() {
    override fun onNewToken(token: String) {
        super.onNewToken(token)
        Log.i("PushService", "fcm token received")
        val saved = ApiClient.token
        if (saved != null) {
            CoroutineScope(Dispatchers.IO).launch {
                runCatching { ApiClient.create(prefsBaseUrl()).registerPushToken(PushTokenReq(token)) }
            }
        } else {
            getSharedPreferences("push", Context.MODE_PRIVATE).edit().putString("pending_fcm_token", token).apply()
        }
    }

    override fun onMessageReceived(message: RemoteMessage) {
        val title = message.notification?.title ?: message.data["title"] ?: "TA Smart System"
        val body = message.notification?.body ?: message.data["body"] ?: ""
        val manager = getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel("alerts", "Smart home alerts", NotificationManager.IMPORTANCE_HIGH)
        )
        val notification = NotificationCompat.Builder(this, "alerts")
            .setSmallIcon(android.R.drawable.ic_dialog_info)
            .setContentTitle(title)
            .setContentText(body)
            .setAutoCancel(true)
            .build()
        runCatching { manager.notify(title.hashCode(), notification) }
    }

    private fun prefsBaseUrl(): String =
        getSharedPreferences("auth", Context.MODE_PRIVATE).getString("base_url", "http://10.0.2.2:8080/")
            ?: "http://10.0.2.2:8080/"
}
