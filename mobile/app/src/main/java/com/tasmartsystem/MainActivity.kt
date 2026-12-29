package com.tasmartsystem

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.google.gson.JsonArray
import com.google.gson.JsonObject
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.net.URI

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContent {
            MaterialTheme {
                AppRoot()
            }
        }
    }
}

/* ---------- small JSON helpers ---------- */

fun JsonObject.s(k: String): String? = if (has(k) && !get(k).isJsonNull) get(k).asString else null
fun JsonObject.b(k: String, def: Boolean = false): Boolean = if (has(k) && get(k).isJsonPrimitive) get(k).asBoolean else def
fun JsonObject.n(k: String, def: Double = 0.0): Double = if (has(k) && get(k).isJsonPrimitive) get(k).asDouble else def
fun JsonObject.o(k: String): JsonObject = if (has(k) && get(k).isJsonObject) get(k).asJsonObject else JsonObject()
fun JsonObject.arr(k: String): JsonArray = if (has(k) && get(k).isJsonArray) get(k).asJsonArray else JsonArray()

@Composable
fun AppRoot() {
    val context = LocalContext.current
    val prefs = remember { context.getSharedPreferences("auth", Context.MODE_PRIVATE) }
    var baseUrl by remember { mutableStateOf(prefs.getString("base_url", "http://10.0.2.2:8080/") ?: "http://10.0.2.2:8080/") }
    var token by remember { mutableStateOf(prefs.getString("access_token", null)) }
    val scope = rememberCoroutineScope()
    val mqttManager = remember { MqttManager(scope) }

    fun saveAuth(access: String, refresh: String?) {
        ApiClient.token = access
        token = access
        prefs.edit().putString("access_token", access).putString("base_url", baseUrl)
            .apply { if (refresh != null) putString("refresh_token", refresh) }.apply()
        // register pending FCM token if PushService stored one before login
        val pending = context.getSharedPreferences("push", Context.MODE_PRIVATE)
            .getString("pending_fcm_token", null)
        if (pending != null) {
            scope.launch {
                runCatching {
                    ApiClient.create(baseUrl).registerPushToken(PushTokenReq(pending))
                }
            }
        }
    }

    LaunchedEffect(token) {
        ApiClient.token = token
    }

    if (token == null) {
        AuthScreen(
            baseUrlInitial = baseUrl,
            onBaseUrlChange = { baseUrl = it },
            onAuthed = { access, refresh -> saveAuth(access, refresh) },
        )
    } else {
        HomeScreen(
            baseUrl = baseUrl,
            mqttManager = mqttManager,
            onLogout = {
                token = null
                ApiClient.token = null
                prefs.edit().remove("access_token").remove("refresh_token").apply()
                mqttManager.disconnect()
            },
            onTokenRefreshed = { access, refresh -> saveAuth(access, refresh) },
        )
    }
}

@Composable
fun AuthScreen(baseUrlInitial: String, onBaseUrlChange: (String) -> Unit, onAuthed: (String, String?) -> Unit) {
    val scope = rememberCoroutineScope()
    var baseUrl by remember { mutableStateOf(baseUrlInitial) }
    var email by remember { mutableStateOf("") }
    var name by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var error by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier.fillMaxSize().padding(16.dp).verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text("TA Smart System", style = MaterialTheme.typography.headlineMedium)
        Text("Login atau register untuk mulai.", style = MaterialTheme.typography.bodyMedium)
        OutlinedTextField(baseUrl, { baseUrl = it; onBaseUrlChange(it) }, label = { Text("Server base URL") }, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(email, { email = it }, label = { Text("Email") }, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(name, { name = it }, label = { Text("Nama (register)") }, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(password, { password = it }, label = { Text("Password") }, modifier = Modifier.fillMaxWidth())

        fun doLogin() {
            busy = true; error = ""
            scope.launch {
                try {
                    val api = ApiClient.create(baseUrl)
                    val resp = api.login(LoginReq(email.trim(), password)).requireBody()
                    onAuthed(resp.s("access_token") ?: throw IllegalStateException("no access_token"), resp.s("refresh_token"))
                } catch (e: Exception) {
                    error = e.message ?: "login gagal"
                } finally { busy = false }
            }
        }
        fun doRegister() {
            busy = true; error = ""
            scope.launch {
                try {
                    val api = ApiClient.create(baseUrl)
                    api.register(RegisterReq(email.trim(), name.trim().ifEmpty { email.trim() }, password)).requireBody()
                    val resp = api.login(LoginReq(email.trim(), password)).requireBody()
                    onAuthed(resp.s("access_token") ?: throw IllegalStateException("no access_token"), resp.s("refresh_token"))
                } catch (e: Exception) {
                    error = e.message ?: "register gagal"
                } finally { busy = false }
            }
        }

        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { doLogin() }, enabled = !busy) { Text("Login") }
            OutlinedButton(onClick = { doRegister() }, enabled = !busy) { Text("Register") }
        }
        if (error.isNotEmpty()) Text(error, color = MaterialTheme.colorScheme.error)
    }
}

@Composable
fun HomeScreen(
    baseUrl: String,
    mqttManager: MqttManager,
    onLogout: () -> Unit,
    onTokenRefreshed: (String, String?) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val prefs = remember { context.getSharedPreferences("auth", Context.MODE_PRIVATE) }
    val api = remember(baseUrl) { ApiClient.create(baseUrl) }
    val ble = remember { BleManager(context) }

    var error by remember { mutableStateOf("") }
    var status by remember { mutableStateOf("") }
    var estates by remember { mutableStateOf(listOf<JsonObject>()) }
    var selectedEstate by remember { mutableStateOf<String?>(null) }
    var houses by remember { mutableStateOf(listOf<JsonObject>()) }
    var selectedHouse by remember { mutableStateOf<String?>(null) }
    var devices by remember { mutableStateOf(listOf<JsonObject>()) }
    var schedules by remember { mutableStateOf(listOf<JsonObject>()) }
    var selectedDevice by remember { mutableStateOf<String?>(null) }
    var estateName by remember { mutableStateOf("") }
    var houseLabel by remember { mutableStateOf("") }
    var hwId by remember { mutableStateOf("") }
    var gatewayId by remember { mutableStateOf<String?>(null) }
    var claimCode by remember { mutableStateOf("") }
    var deviceType by remember { mutableStateOf("light") }
    var deviceName by remember { mutableStateOf("") }
    var deviceMac by remember { mutableStateOf("") }
    var cron by remember { mutableStateOf("0 18 * * *") }
    var timezone by remember { mutableStateOf("Asia/Jakarta") }
    var schedPower by remember { mutableStateOf(true) }
    val liveStates = remember { mutableStateMapOf<String, JsonObject>() }
    val cmdStatus = remember { mutableStateMapOf<String, String>() }
    var bleFound by remember { mutableStateOf(listOf<BleManager.Found>()) }
    var bleGateway by remember { mutableStateOf<BleManager.Found?>(null) }
    var provSsid by remember { mutableStateOf("") }
    var provPass by remember { mutableStateOf("") }
    var provMqttHost by remember { mutableStateOf("10.0.2.2") }
    var provMqttPort by remember { mutableStateOf("18883") }
    var provMqttUser by remember { mutableStateOf("gw-sim-1") }
    var provMqttPass by remember { mutableStateOf("sim1pass") }
    var bleBusy by remember { mutableStateOf(false) }

    fun showError(e: Exception) {
        error = e.message ?: e.toString()
    }

    suspend fun loadMe() {
        val me = api.me().requireBody()
        val seen = linkedSetOf<String>()
        val list = mutableListOf<JsonObject>()
        for (m in me.arr("memberships")) {
            val e = m.asJsonObject
            val id = e.s("estate_id") ?: continue
            if (seen.add(id)) list.add(e)
        }
        estates = list
    }

    suspend fun loadHouses(estateId: String) {
        val arr = api.listHouses(estateId).requireArray()
        houses = arr.map { it.asJsonObject }
    }

    suspend fun loadDevices(houseId: String) {
        val arr = api.listDevices(houseId).requireArray()
        devices = arr.map { it.asJsonObject }
    }

    suspend fun loadSchedules(deviceId: String) {
        val arr = api.listSchedules(deviceId).requireArray()
        schedules = arr.map { it.asJsonObject }
    }

    suspend fun refreshTokenIfNeeded(): Boolean {
        val refresh = prefs.getString("refresh_token", null) ?: return false
        return try {
            val resp = refreshViaApi(api, refresh)
            val access = resp.s("access_token") ?: return false
            onTokenRefreshed(access, resp.s("refresh_token"))
            true
        } catch (_: Exception) {
            false
        }
    }

    suspend fun <T> callWithRefresh(block: suspend () -> T): T {
        return try {
            block()
        } catch (e: IllegalStateException) {
            if (e.message?.contains("401") == true && refreshTokenIfNeeded()) block() else throw e
        }
    }

    suspend fun sendDeviceCommand(device: JsonObject, payload: JsonObject) {
        val deviceId = device.s("id") ?: return
        try {
            val cmd = callWithRefresh {
                api.createCommand(deviceId, CreateCommandReq(payload, source = "app")).requireBody()
            }
            val requestId = cmd.s("request_id") ?: run {
                cmdStatus[deviceId] = "gagal: tidak ada request_id"
                return
            }
            cmdStatus[deviceId] = "status=pending"
            repeat(30) {
                delay(1000)
                val current = runCatching {
                    callWithRefresh { api.getCommand(requestId).requireBody() }
                }.getOrNull() ?: return@repeat
                val st = current.s("status") ?: "?"
                cmdStatus[deviceId] = "status=$st"
                if (st != "pending") {
                    selectedHouse?.let { runCatching { loadDevices(it) } }
                    return
                }
            }
            cmdStatus[deviceId] = "status=timeout"
        } catch (e: Exception) {
            cmdStatus[deviceId] = "gagal: ${e.message}"
        }
    }

    LaunchedEffect(Unit) {
        try {
            callWithRefresh { loadMe() }
        } catch (e: Exception) {
            showError(e as? IllegalStateException ?: IllegalStateException(e.message))
        }
    }

    // Poll devices every 5s as fallback; MQTT updates merge live on top.
    LaunchedEffect(selectedHouse) {
        val houseId = selectedHouse ?: return@LaunchedEffect
        while (true) {
            runCatching { loadDevices(houseId) }
            delay(5000)
        }
    }

    // MQTT live updates for the selected house (own-house topics only).
    LaunchedEffect(selectedHouse, selectedEstate) {
        val houseId = selectedHouse ?: return@LaunchedEffect
        val estateId = selectedEstate ?: return@LaunchedEffect
        val uri = runCatching { URI(baseUrl) }.getOrNull()
        val host = uri?.host ?: "10.0.2.2"
        val mqttHost = if (host == "127.0.0.1" || host == "localhost") "10.0.2.2" else host
        val ssl = uri?.scheme == "https"
        val mqttPort = if (ssl) 18883 else 8883
        mqttManager.connect(
            mqttHost, mqttPort, ssl, null, null,
            listOf(
                "estate/$estateId/house/$houseId/+/+/state",
                "estate/$estateId/house/$houseId/+/+/ack",
            ),
        )
        launch {
            mqttManager.updates.collect { update ->
                val segs = update.topic.split("/")
                if (segs.size == 7) {
                    val devId = segs[5]
                    runCatching {
                        val obj = com.google.gson.JsonParser.parseString(update.payload).asJsonObject
                        if (segs[6] == "state") liveStates[devId] = obj
                        if (segs[6] == "ack") {
                            val req = obj.s("request_id")
                            if (req != null) {
                                for ((dev, msg) in cmdStatus) {
                                    if (msg.contains(req)) cmdStatus[dev] = "status=${obj.s("result") ?: "?"}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Column(
        modifier = Modifier.fillMaxSize().padding(16.dp).verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxWidth()) {
            Text("Dashboard", style = MaterialTheme.typography.headlineSmall)
            TextButton(onClick = onLogout) { Text("Logout") }
        }
        if (status.isNotEmpty()) Text(status, style = MaterialTheme.typography.bodySmall)
        if (error.isNotEmpty()) Text(error, color = MaterialTheme.colorScheme.error)

        SectionTitle("Perumahan")
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(estateName, { estateName = it }, label = { Text("Nama perumahan") }, modifier = Modifier.weight(1f))
            Button(onClick = {
                scope.launch {
                    try {
                        val estate = callWithRefresh { api.createEstate(mapOf("name" to estateName)).requireBody() }
                        selectedEstate = estate.s("id")
                        loadMe()
                        selectedEstate?.let { loadHouses(it) }
                        status = "Estate dibuat"
                    } catch (e: Exception) { showError(e.asIllegal()) }
                }
            }) { Text("Buat") }
        }
        estates.forEach { e ->
            Text(
                "Estate ${e.s("estate_id")} (${e.s("role")})",
                modifier = Modifier.fillMaxWidth().clickable {
                    selectedEstate = e.s("estate_id")
                    selectedHouse = null
                    scope.launch {
                        runCatching { selectedEstate?.let { loadHouses(it) } }
                            .onFailure { showError(it.asIllegal()) }
                    }
                }.padding(vertical = 4.dp),
            )
        }

        if (selectedEstate != null) {
            SectionTitle("Rumah")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(houseLabel, { houseLabel = it }, label = { Text("Label, mis. A1") }, modifier = Modifier.weight(1f))
                Button(onClick = {
                    scope.launch {
                        try {
                            val h = callWithRefresh {
                                api.createHouse(selectedEstate!!, mapOf("label" to houseLabel)).requireBody()
                            }
                            loadHouses(selectedEstate!!)
                            status = "Rumah dibuat: ${h.s("id")}"
                        } catch (e: Exception) { showError(e.asIllegal()) }
                    }
                }) { Text("Buat") }
            }
            houses.forEach { h ->
                Text(
                    "House ${h.s("id")} — ${h.s("label")}",
                    modifier = Modifier.fillMaxWidth().clickable {
                        selectedHouse = h.s("id")
                        liveStates.clear()
                        scope.launch {
                            runCatching { selectedHouse?.let { loadDevices(it) } }
                                .onFailure { showError(it.asIllegal()) }
                        }
                    }.padding(vertical = 4.dp),
                )
            }
        }

        if (selectedHouse != null) {
            SectionTitle("Gateway")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(hwId, { hwId = it }, label = { Text("Hardware ID") }, modifier = Modifier.weight(1f))
                Button(onClick = {
                    scope.launch {
                        try {
                            val gw = callWithRefresh {
                                api.createGateway(selectedHouse!!, mapOf("hw_id" to hwId)).requireBody()
                            }
                            gatewayId = gw.s("id")
                            claimCode = gw.s("claim_code") ?: ""
                            status = "Gateway ${gw.s("id")} user=${gw.s("mqtt_username")} claim_code=$claimCode (sekali tampil)"
                        } catch (e: Exception) { showError(e.asIllegal()) }
                    }
                }) { Text("Buat") }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(claimCode, { claimCode = it }, label = { Text("Claim code") }, modifier = Modifier.weight(1f))
                OutlinedButton(onClick = {
                    scope.launch {
                        try {
                            callWithRefresh { api.claimGateway(mapOf("claim_code" to claimCode)).requireBody() }
                            status = "Gateway berhasil di-claim"
                        } catch (e: Exception) { showError(e.asIllegal()) }
                    }
                }) { Text("Claim") }
            }

            SectionTitle("Device")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                ChipRow(options = listOf("light", "gate", "ac", "tv"), value = deviceType, onChange = { deviceType = it })
                OutlinedTextField(deviceName, { deviceName = it }, label = { Text("Nama") }, modifier = Modifier.weight(1f))
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(deviceMac, { deviceMac = it }, label = { Text("BLE MAC") }, modifier = Modifier.weight(1f))
                Button(onClick = {
                    scope.launch {
                        try {
                            val gwId = gatewayId ?: run {
                                status = "Buat gateway dulu untuk mendapatkan gateway_id"
                                return@launch
                            }
                            val body = mutableMapOf<String, Any>(
                                "device_type" to deviceType,
                                "name" to deviceName.ifEmpty { deviceType },
                                "ble_mac" to deviceMac.ifEmpty { "AA:BB:CC:DD:EE:FF" },
                            )
                            callWithRefresh { api.createDevice(gwId, body).requireBody() }
                            loadDevices(selectedHouse!!)
                            status = "Device dibuat"
                        } catch (e: Exception) { showError(e.asIllegal()) }
                    }
                }) { Text("Buat device") }
            }
            OutlinedButton(onClick = {
                scope.launch { runCatching { loadDevices(selectedHouse!!) }.onFailure { showError(it.asIllegal()) } }
            }) { Text("Refresh devices") }

            devices.forEach { device ->
                DeviceCard(
                    device = device,
                    liveState = liveStates[device.s("id")],
                    statusText = cmdStatus[device.s("id")] ?: "",
                    bleGateway = bleGateway,
                    onSelect = { selectedDevice = device.s("id") },
                    onSendCommand = { payload ->
                        scope.launch {
                            sendDeviceCommand(device, payload)
                        }
                    },
                    onLocalBle = { payload ->
                        scope.launch {
                            val gwDev = bleGateway
                            if (gwDev == null) {
                                status = "Scan dan pilih gateway BLE di bagian Provisioning untuk kontrol lokal"
                                return@launch
                            }
                            val full = payload.deepCopy().apply {
                                addProperty("dev_id", device.s("id"))
                                addProperty("type", device.s("type"))
                            }
                            val result = ble.writeCharacteristic(
                                gwDev.device, BleContract.SVC, BleContract.CMD_CHR,
                                full.toString().toByteArray(Charsets.UTF_8),
                            )
                            status = result.fold(
                                onSuccess = { "Kontrol lokal BLE terkirim ke gateway" },
                                onFailure = { "BLE lokal gagal: ${it.message}" },
                            )
                        }
                    },
                )
            }

            SectionTitle("Jadwal (disimpan di gateway, jalan offline)")
            Text("Device terpilih: ${selectedDevice ?: "(tap kartu device)"}", style = MaterialTheme.typography.bodySmall)
            OutlinedTextField(cron, { cron = it }, label = { Text("Cron 5 field") }, modifier = Modifier.fillMaxWidth())
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(timezone, { timezone = it }, label = { Text("Timezone") }, modifier = Modifier.weight(1f))
                Text("Power")
                Switch(checked = schedPower, onCheckedChange = { schedPower = it })
            }
            Button(onClick = {
                scope.launch {
                    try {
                        val devId = selectedDevice ?: run { status = "Pilih device dulu"; return@launch }
                        val action = JsonObject().apply {
                            addProperty("action", "SET")
                            addProperty("power", schedPower)
                        }
                        callWithRefresh {
                            api.createSchedule(devId, CreateScheduleReq(cron.trim(), timezone.trim(), action)).requireBody()
                        }
                        loadSchedules(devId)
                        status = "Jadwal dibuat dan disinkron ke gateway"
                    } catch (e: Exception) { showError(e.asIllegal()) }
                }
            }) { Text("Buat jadwal") }
            schedules.forEach { s ->
                Text("cron=${s.s("cron")} tz=${s.s("timezone")} enabled=${s.b("enabled")}", style = MaterialTheme.typography.bodySmall)
            }

            SectionTitle("Provisioning Wi-Fi gateway via BLE + kontrol lokal")
            Text(
                "Gateway tanpa Wi-Fi mengiklankan SHGW-*. Tap gateway untuk menulis config, lalu gateway reboot dan tersambung broker.",
                style = MaterialTheme.typography.bodySmall,
            )
            OutlinedTextField(provSsid, { provSsid = it }, label = { Text("Wi-Fi SSID") }, modifier = Modifier.fillMaxWidth())
            OutlinedTextField(provPass, { provPass = it }, label = { Text("Wi-Fi password") }, modifier = Modifier.fillMaxWidth())
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(provMqttHost, { provMqttHost = it }, label = { Text("MQTT host") }, modifier = Modifier.weight(1f))
                OutlinedTextField(provMqttPort, { provMqttPort = it }, label = { Text("Port") }, modifier = Modifier.weight(0.6f))
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(provMqttUser, { provMqttUser = it }, label = { Text("MQTT user") }, modifier = Modifier.weight(1f))
                OutlinedTextField(provMqttPass, { provMqttPass = it }, label = { Text("MQTT pass") }, modifier = Modifier.weight(1f))
            }
            val blePerms = if (Build.VERSION.SDK_INT >= 31) {
                arrayOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)
            } else {
                arrayOf(Manifest.permission.ACCESS_FINE_LOCATION)
            }
            val permLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { grants ->
                if (grants.values.all { it }) {
                    bleBusy = true
                    scope.launch {
                        val found = ble.scan("SHGW-")
                        bleFound = found
                        bleBusy = false
                        status = if (found.isEmpty()) "Gateway BLE tidak ditemukan" else "Ditemukan ${found.size} gateway, tap untuk provisioning"
                    }
                } else {
                    status = "Izin BLE ditolak"
                }
            }
            Button(
                onClick = {
                    val missing = blePerms.filter {
                        ContextCompat.checkSelfPermission(context, it) != PackageManager.PERMISSION_GRANTED
                    }
                    if (missing.isEmpty()) {
                        bleBusy = true
                        scope.launch {
                            val found = ble.scan("SHGW-")
                            bleFound = found
                            bleBusy = false
                            status = if (found.isEmpty()) "Gateway BLE tidak ditemukan" else "Ditemukan ${found.size} gateway, tap untuk provisioning"
                        }
                    } else {
                        permLauncher.launch(missing.toTypedArray())
                    }
                },
                enabled = !bleBusy,
            ) { Text(if (bleBusy) "Mencari..." else "Scan gateway BLE") }
            bleFound.forEach { found ->
                Text(
                    "${found.name} (${found.address})",
                    modifier = Modifier.fillMaxWidth().clickable {
                        bleGateway = found
                        scope.launch {
                            val json = JsonObject().apply {
                                addProperty("ssid", provSsid); addProperty("pass", provPass)
                                addProperty("mqtt_host", provMqttHost)
                                addProperty("mqtt_port", provMqttPort.toIntOrNull() ?: 8883)
                                addProperty("mqtt_user", provMqttUser); addProperty("mqtt_pass", provMqttPass)
                                addProperty("estate_id", selectedEstate ?: "")
                                addProperty("house_id", selectedHouse ?: "")
                                addProperty("gw_id", gatewayId ?: "33333333-3333-3333-3333-333333333333")
                            }
                            val result = ble.writeCharacteristic(
                                found.device, BleContract.PROV_SVC, BleContract.PROV_CHR,
                                json.toString().toByteArray(Charsets.UTF_8),
                            )
                            status = result.fold(
                                onSuccess = { "Config terkirim, gateway reboot dan menyambung Wi-Fi" },
                                onFailure = { "Provisioning gagal: ${it.message}" },
                            )
                        }
                    }.padding(vertical = 4.dp),
                )
            }
            bleGateway?.let { Text("Gateway BLE terpilih: ${it.name}", style = MaterialTheme.typography.bodySmall) }
        }
    }
}

@Composable
fun ChipRow(options: List<String>, value: String, onChange: (String) -> Unit) {
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        options.forEach { opt ->
            FilterChip(selected = value == opt, onClick = { onChange(opt) }, label = { Text(opt) })
        }
    }
}

@Composable
fun SectionTitle(text: String) {
    Text(text, style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 10.dp))
}

@Composable
fun DeviceCard(
    device: JsonObject,
    liveState: JsonObject?,
    statusText: String,
    bleGateway: BleManager.Found?,
    onSelect: () -> Unit,
    onSendCommand: (JsonObject) -> Unit,
    onLocalBle: (JsonObject) -> Unit,
) {
    val id = device.s("id") ?: ""
    val type = device.s("type") ?: "light"
    val state = liveState ?: device.o("state")
    var power by remember(id) { mutableStateOf(state.b("power")) }
    var temp by remember(id) { mutableStateOf(state.n("temp_c", 24.0).toFloat()) }
    var mode by remember(id) { mutableStateOf(state.s("mode") ?: "COOL") }
    var fan by remember(id) { mutableStateOf(state.s("fan_speed") ?: "AUTO") }
    var volume by remember(id) { mutableStateOf(state.n("volume", 10.0).toFloat()) }
    var input by remember(id) { mutableStateOf(state.s("input") ?: "HDMI1") }
    var confirmGate by remember { mutableStateOf<String?>(null) }

    Column(
        modifier = Modifier.fillMaxWidth().clickable { onSelect() }.padding(vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(
            "$type — ${device.s("name")} ${if (device.b("state_assumed")) "(perkiraan)" else ""}",
            style = MaterialTheme.typography.titleSmall,
        )
        Text("state=$state", style = MaterialTheme.typography.bodySmall)
        when (type) {
            "light" -> {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Switch(checked = power, onCheckedChange = { power = it })
                    Button(onClick = {
                        onSendCommand(JsonObject().apply {
                            addProperty("action", "SET"); addProperty("power", power)
                        })
                    }) { Text("Kirim") }
                }
            }
            "gate" -> {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(onClick = { confirmGate = "OPEN" }) { Text("Buka gerbang") }
                    OutlinedButton(onClick = { confirmGate = "CLOSE" }) { Text("Tutup gerbang") }
                }
            }
            "ac" -> {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Switch(checked = power, onCheckedChange = { power = it })
                    Text("Suhu ${temp.toInt()}°C")
                }
                Slider(value = temp, onValueChange = { temp = it }, valueRange = 16f..30f)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("COOL", "HEAT", "DRY", "FAN").forEach { m ->
                        FilterChip(selected = mode == m, onClick = { mode = m }, label = { Text(m) })
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("AUTO", "LOW", "MED", "HIGH").forEach { f ->
                        FilterChip(selected = fan == f, onClick = { fan = f }, label = { Text(f) })
                    }
                }
                Button(onClick = {
                    onSendCommand(JsonObject().apply {
                        addProperty("action", "SET"); addProperty("power", power)
                        addProperty("temp_c", temp.toInt()); addProperty("mode", mode); addProperty("fan_speed", fan)
                    })
                }) { Text("Kirim ke AC") }
            }
            "tv" -> {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Switch(checked = power, onCheckedChange = { power = it })
                    Text("Volume ${volume.toInt()}")
                }
                Slider(value = volume, onValueChange = { volume = it }, valueRange = 0f..50f)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("HDMI1", "HDMI2", "TV").forEach { inp ->
                        FilterChip(selected = input == inp, onClick = { input = inp }, label = { Text(inp) })
                    }
                }
                Button(onClick = {
                    onSendCommand(JsonObject().apply {
                        addProperty("action", "SET"); addProperty("power", power)
                        addProperty("volume", volume.toInt()); addProperty("input", input)
                    })
                }) { Text("Kirim ke TV") }
            }
        }
        if (bleGateway != null) {
            OutlinedButton(onClick = {
                onLocalBle(JsonObject().apply {
                    addProperty("action", "SET"); addProperty("power", power)
                })
            }) { Text("Kontrol lokal via BLE gateway") }
        }
        if (statusText.isNotEmpty()) Text(statusText, style = MaterialTheme.typography.bodySmall)
    }

    confirmGate?.let { action ->
        AlertDialog(
            onDismissRequest = { confirmGate = null },
            title = { Text("Konfirmasi gerbang") },
            text = { Text(if (action == "OPEN") "Buka gerbang rumah ini?" else "Tutup gerbang rumah ini?") },
            confirmButton = {
                TextButton(onClick = {
                    confirmGate = null
                    onSendCommand(JsonObject().apply { addProperty("action", action) })
                }) { Text("Ya") }
            },
            dismissButton = {
                TextButton(onClick = { confirmGate = null }) { Text("Batal") }
            },
        )
    }
}

suspend fun refreshViaApi(api: SmartHomeApi, refreshToken: String): JsonObject =
    api.refresh(mapOf("refresh_token" to refreshToken)).requireBody()

fun Throwable.asIllegal(): IllegalStateException =
    this as? IllegalStateException ?: IllegalStateException(message ?: toString())
