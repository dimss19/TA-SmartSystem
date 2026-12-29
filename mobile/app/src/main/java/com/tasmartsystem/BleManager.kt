package com.tasmartsystem

import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanResult
import android.content.Context
import android.os.Build
import kotlinx.coroutines.suspendCancellableCoroutine
import java.util.UUID
import kotlin.coroutines.resume

/** BLE UUIDs shared with firmware/common/contracts.h (16-bit IDs expanded). */
object BleContract {
    fun uuid16(id: Int): UUID = UUID.fromString("0000" + "%04x".format(id) + "-0000-1000-8000-00805f9b34fb")
    val PROV_CHR = uuid16(0xFF11)
    val PROV_SVC = uuid16(0xFF10)
    val CMD_CHR = uuid16(0xFF01)
    val SVC = uuid16(0xFF00)
}

/** Minimal BLE helper: scan by advertised name prefix, connect, write one characteristic. */
class BleManager(context: Context) {
    private val bluetoothManager = context.getSystemService(Context.BLUETOOTH_SERVICE) as BluetoothManager
    private val adapter = bluetoothManager.adapter

    data class Found(val device: BluetoothDevice, val name: String, val address: String)

    suspend fun scan(prefix: String, timeoutMs: Long = 12_000): List<Found> {
        val scanner = adapter?.bluetoothLeScanner ?: return emptyList()
        val results = mutableListOf<Found>()
        return suspendCancellableCoroutine { cont ->
            val callback = object : ScanCallback() {
                override fun onScanResult(callbackType: Int, result: ScanResult) {
                    val name = result.device.name ?: result.scanRecord?.deviceName ?: return
                    if (name.startsWith(prefix)) {
                        synchronized(results) {
                            if (results.none { it.address == result.device.address }) {
                                results.add(Found(result.device, name, result.device.address))
                            }
                        }
                    }
                }
            }
            try {
                scanner.startScan(callback)
            } catch (e: SecurityException) {
                if (cont.isActive) cont.resume(emptyList())
                return@suspendCancellableCoroutine
            }
            android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({
                runCatching { scanner.stopScan(callback) }
                if (cont.isActive) cont.resume(results)
            }, timeoutMs)
            cont.invokeOnCancellation { runCatching { scanner.stopScan(callback) } }
        }
    }

    /** Connect, discover, write [payload] to [chrUuid] on [svcUuid], then disconnect. */
    suspend fun writeCharacteristic(
        device: BluetoothDevice,
        svcUuid: UUID,
        chrUuid: UUID,
        payload: ByteArray,
    ): Result<Unit> = suspendCancellableCoroutine { cont ->
        var done = false
        fun finish(r: Result<Unit>) {
            if (!done) {
                done = true
                if (cont.isActive) cont.resume(r)
            }
        }
        val callback = object : BluetoothGattCallback() {
            override fun onConnectionStateChange(gatt: BluetoothGatt, status: Int, newState: Int) {
                if (newState == BluetoothProfile.STATE_CONNECTED) {
                    gatt.discoverServices()
                } else if (newState == BluetoothProfile.STATE_DISCONNECTED) {
                    finish(Result.failure(IllegalStateException("BLE disconnected (gatt status $status)")))
                    gatt.close()
                }
            }

            override fun onServicesDiscovered(gatt: BluetoothGatt, status: Int) {
                val chr = gatt.getService(svcUuid)?.getCharacteristic(chrUuid)
                if (chr == null) {
                    finish(Result.failure(IllegalStateException("characteristic not found")))
                    gatt.disconnect()
                    return
                }
                var ok = false
                if (Build.VERSION.SDK_INT >= 33) {
                    ok = gatt.writeCharacteristic(chr, payload, BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT) ==
                        BluetoothGatt.GATT_SUCCESS
                } else {
                    // Pre-API33 overload removed from compileSdk 35 stubs; invoke via reflection.
                    @Suppress("DEPRECATION")
                    chr.writeType = BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
                    ok = runCatching {
                        val m = BluetoothGatt::class.java.getMethod(
                            "writeCharacteristic",
                            BluetoothGattCharacteristic::class.java,
                            ByteArray::class.java,
                        )
                        m.invoke(gatt, chr, payload) as Boolean
                    }.getOrDefault(false)
                }
                if (!ok) {
                    finish(Result.failure(IllegalStateException("BLE write failed")))
                    gatt.disconnect()
                }
            }

            override fun onCharacteristicWrite(gatt: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int) {
                gatt.disconnect()
                finish(
                    if (status == BluetoothGatt.GATT_SUCCESS) Result.success(Unit)
                    else Result.failure(IllegalStateException("BLE write status $status"))
                )
            }
        }
        val gatt = try {
            device.connectGatt(null, false, callback)
        } catch (e: SecurityException) {
            finish(Result.failure(e))
            null
        }
        cont.invokeOnCancellation { runCatching { gatt?.disconnect(); gatt?.close() } }
    }
}
