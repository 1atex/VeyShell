package tech.veyshell.client

import android.os.Bundle
import android.view.WindowManager
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodChannel

class MainActivity : FlutterActivity() {
    private var pairing: MethodChannel? = null
    private var pending: MethodChannel.Result? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        super.onCreate(savedInstanceState)
    }

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        pairing = MethodChannel(flutterEngine.dartExecutor.binaryMessenger, "tech.veyshell.client/pairing")
        pairing?.setMethodCallHandler { call, result ->
            when {
                call.method != "scan" -> result.notImplemented()
                pending != null -> result.error("busy", null, null)
                else -> scan(result)
            }
        }
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        pairing?.setMethodCallHandler(null)
        pairing = null
        pending?.success(null)
        pending = null
        super.cleanUpFlutterEngine(flutterEngine)
    }

    private fun scan(result: MethodChannel.Result) {
        pending = result
        try {
            val options = GmsBarcodeScannerOptions.Builder()
                .setBarcodeFormats(Barcode.FORMAT_QR_CODE)
                .enableAutoZoom()
                .build()
            // An Activity-scoped listener would be removed when the scanner opens.
            GmsBarcodeScanning.getClient(this, options).startScan().addOnCompleteListener { task ->
                if (pending !== result) return@addOnCompleteListener
                pending = null
                when {
                    task.isCanceled -> result.success(null)
                    !task.isSuccessful -> result.error("unavailable", null, null)
                    else -> {
                        // Pass only a bounded QR payload. Dart validates the full key.
                        val text = task.result.rawValue
                        result.success(text?.takeIf { it.length <= 256 && it.startsWith("veyshell:link:") } ?: "")
                    }
                }
            }
        } catch (_: RuntimeException) {
            pending = null
            result.error("unavailable", null, null)
        }
    }
}
