package com.tasmartsystem

import com.google.gson.JsonObject
import okhttp3.OkHttpClient
import retrofit2.Response
import retrofit2.Retrofit
import retrofit2.converter.gson.GsonConverterFactory
import retrofit2.http.Body
import retrofit2.http.GET
import retrofit2.http.POST
import retrofit2.http.Path
import java.util.concurrent.TimeUnit

data class LoginReq(val email: String, val password: String)

data class RegisterReq(val email: String, val name: String, val password: String)

data class CreateCommandReq(
    val payload: JsonObject,
    val ttl_s: Int? = null,
    val source: String = "app",
)

data class CreateScheduleReq(
    val cron: String,
    val timezone: String,
    val action: JsonObject,
    val enabled: Boolean = true,
)

data class PushTokenReq(val fcm_token: String)

interface SmartHomeApi {
    @POST("auth/register")
    suspend fun register(@Body body: RegisterReq): Response<JsonObject>

    @POST("auth/login")
    suspend fun login(@Body body: LoginReq): Response<JsonObject>

    @POST("auth/refresh")
    suspend fun refresh(@Body body: Map<String, String>): Response<JsonObject>

    @GET("me")
    suspend fun me(): Response<JsonObject>

    @POST("estates")
    suspend fun createEstate(@Body body: Map<String, String>): Response<JsonObject>

    @GET("estates/{estateId}/houses")
    suspend fun listHouses(@Path("estateId") estateId: String): Response<com.google.gson.JsonArray>

    @POST("estates/{estateId}/houses")
    suspend fun createHouse(
        @Path("estateId") estateId: String,
        @Body body: Map<String, String>,
    ): Response<JsonObject>

    @POST("houses/{houseId}/gateways")
    suspend fun createGateway(
        @Path("houseId") houseId: String,
        @Body body: Map<String, String>,
    ): Response<JsonObject>

    @POST("gateways/claim")
    suspend fun claimGateway(@Body body: Map<String, String>): Response<JsonObject>

    @POST("gateways/{gatewayId}/devices")
    suspend fun createDevice(
        @Path("gatewayId") gatewayId: String,
        @Body body: Map<String, Any>,
    ): Response<JsonObject>

    @GET("houses/{houseId}/devices")
    suspend fun listDevices(@Path("houseId") houseId: String): Response<com.google.gson.JsonArray>

    @POST("devices/{deviceId}/commands")
    suspend fun createCommand(
        @Path("deviceId") deviceId: String,
        @Body body: CreateCommandReq,
    ): Response<JsonObject>

    @GET("commands/{requestId}")
    suspend fun getCommand(@Path("requestId") requestId: String): Response<JsonObject>

    @GET("devices/{deviceId}/schedules")
    suspend fun listSchedules(@Path("deviceId") deviceId: String): Response<com.google.gson.JsonArray>

    @POST("devices/{deviceId}/schedules")
    suspend fun createSchedule(
        @Path("deviceId") deviceId: String,
        @Body body: CreateScheduleReq,
    ): Response<JsonObject>

    @POST("push-tokens")
    suspend fun registerPushToken(@Body body: PushTokenReq): Response<JsonObject>
}

object ApiClient {
    @Volatile
    var token: String? = null

    fun create(baseUrl: String): SmartHomeApi {
        val client = OkHttpClient.Builder()
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(30, TimeUnit.SECONDS)
            .addInterceptor { chain ->
                val req = chain.request().newBuilder().apply {
                    token?.let { header("Authorization", "Bearer $it") }
                }.build()
                chain.proceed(req)
            }
            .build()
        val normalized = if (baseUrl.endsWith("/")) baseUrl else "$baseUrl/"
        return Retrofit.Builder()
            .baseUrl(normalized)
            .client(client)
            .addConverterFactory(GsonConverterFactory.create())
            .build()
            .create(SmartHomeApi::class.java)
    }
}

fun Response<JsonObject>.requireBody(): JsonObject {
    if (!isSuccessful) {
        val msg = errorBody()?.string().orEmpty().take(300)
        throw IllegalStateException("HTTP ${code()}: $msg")
    }
    return body() ?: JsonObject()
}

fun <T> Response<T>.requireArray(errorBodyText: () -> String = { "" }): T {
    if (!isSuccessful) {
        val msg = errorBody()?.string().orEmpty().take(300)
        throw IllegalStateException("HTTP ${code()}: $msg")
    }
    return body() ?: throw IllegalStateException("empty response")
}
