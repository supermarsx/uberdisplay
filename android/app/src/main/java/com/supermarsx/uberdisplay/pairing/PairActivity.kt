package com.supermarsx.uberdisplay.pairing

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import com.google.android.material.appbar.MaterialToolbar
import com.google.android.material.button.MaterialButton
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeCallback
import com.journeyapps.barcodescanner.BarcodeResult
import com.journeyapps.barcodescanner.BarcodeView
import com.journeyapps.barcodescanner.CameraPreview
import com.journeyapps.barcodescanner.DefaultDecoderFactory
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.ui.Backdrop
import com.supermarsx.uberdisplay.ui.MirrorActivity
import com.supermarsx.uberdisplay.ui.SessionUi
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Pairs this device with a PC from the QR code the PC shows: scan it (or paste the same
 * link as text), and the exchange in [PairingClient] does the rest. Other screens open this
 * by class name, so the name stays as it is.
 */
class PairActivity : AppCompatActivity() {
    private enum class Phase { SCAN, WORKING, PAIRED, FAILED }

    private lateinit var scanner: BarcodeView
    private lateinit var cameraPanel: View
    private lateinit var cameraNote: TextView
    private lateinit var cameraButton: MaterialButton
    private lateinit var link: EditText

    private var phase = Phase.SCAN
    private var cameraAsked = false
    private var cameraFailed = false
    private var scannerRunning = false
    private var client: PairingClient? = null

    /** This screen started the listener for the PC, so it also lets go of it. */
    private var listening = false

    /** The display screen took over the listener; leaving this screen must not stop it. */
    private var handedOver = false

    private val requestCamera =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) {
            cameraAsked = true
            render()
        }

    private val onScanned = object : BarcodeCallback {
        override fun barcodeResult(result: BarcodeResult) {
            if (phase == Phase.SCAN) start(result.text)
        }
    }

    private val cameraState = object : CameraPreview.StateListener {
        override fun previewSized() = Unit
        override fun previewStarted() = Unit
        override fun previewStopped() = Unit
        override fun cameraClosed() = Unit

        override fun cameraError(error: Exception?) {
            cameraFailed = true
            render()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_pair)
        Backdrop.install(this, R.drawable.bg_settings)
        cameraAsked = savedInstanceState?.getBoolean(KEY_CAMERA_ASKED) ?: false

        findViewById<MaterialToolbar>(R.id.pairToolbar).setNavigationOnClickListener { finish() }
        scanner = findViewById(R.id.pairScanner)
        cameraPanel = findViewById(R.id.pairCameraPanel)
        cameraNote = findViewById(R.id.pairCameraNote)
        cameraButton = findViewById(R.id.pairCameraButton)
        link = findViewById(R.id.pairLink)

        scanner.decoderFactory = DefaultDecoderFactory(listOf(BarcodeFormat.QR_CODE))
        scanner.addStateListener(cameraState)

        cameraButton.setOnClickListener {
            if (cameraBlocked()) openAppSettings() else requestCamera.launch(Manifest.permission.CAMERA)
        }
        findViewById<View>(R.id.pairPaste).setOnClickListener { paste() }
        findViewById<View>(R.id.pairStart).setOnClickListener { start(link.text.toString()) }
        link.setOnEditorActionListener { _, action, _ ->
            if (action == EditorInfo.IME_ACTION_GO) {
                start(link.text.toString())
                true
            } else {
                false
            }
        }
        findViewById<View>(R.id.pairAgain).setOnClickListener {
            phase = Phase.SCAN
            cameraFailed = false
            render()
        }
        findViewById<View>(R.id.pairDone).setOnClickListener { finish() }
        findViewById<View>(R.id.pairOpen).setOnClickListener {
            handedOver = true
            startActivity(Intent(this, MirrorActivity::class.java))
            finish()
        }
        render()
    }

    // region camera

    private fun hasCamera() = packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)

    private fun cameraGranted() =
        ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

    /** Asked and refused, and Android will not show the question again. */
    private fun cameraBlocked() = cameraAsked && !cameraGranted() &&
        !ActivityCompat.shouldShowRequestPermissionRationale(this, Manifest.permission.CAMERA)

    private fun openAppSettings() {
        try {
            startActivity(
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null))
            )
        } catch (_: Exception) {
        }
    }

    /** Runs the camera only while this screen is in front, waiting for a code, and allowed to. */
    private fun syncScanner(resumed: Boolean) {
        val wanted = resumed && phase == Phase.SCAN && hasCamera() && cameraGranted() && !cameraFailed
        if (wanted == scannerRunning) return
        scannerRunning = wanted
        if (wanted) {
            scanner.visibility = View.VISIBLE
            scanner.decodeSingle(onScanned)
            scanner.resume()
        } else {
            scanner.stopDecoding()
            scanner.pause()
            scanner.visibility = View.GONE
        }
    }

    // endregion

    private fun paste() {
        val clipboard = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        val text = try {
            clipboard?.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString()
        } catch (_: Exception) {
            null
        }
        if (text.isNullOrBlank()) {
            Toast.makeText(this, R.string.pair_paste_empty, Toast.LENGTH_SHORT).show()
            return
        }
        link.setText(text.trim().take(PairingCode.MAX_TEXT))
        link.setSelection(link.text.length)
    }

    /** Takes a scanned or typed link and, when it reads as a pairing code, runs the exchange. */
    private fun start(text: String) {
        if (phase == Phase.WORKING || phase == Phase.PAIRED) return
        val code = when (val parsed = PairingCode.parse(text, System.currentTimeMillis() / 1000)) {
            is PairingCode.Parsed.Failed -> return fail(parsed.error)
            is PairingCode.Parsed.Ok -> parsed.code
        }
        phase = Phase.WORKING
        show(
            if (code.hostName.isEmpty()) getString(R.string.pair_working_unnamed)
            else getString(R.string.pair_working, code.hostName),
            getString(R.string.pair_working_detail)
        )
        render()

        val identity = Pairing.identity(this)
        val exchange = PairingClient().also { client = it }
        lifecycleScope.launch {
            val outcome = withContext(Dispatchers.IO) { exchange.pair(code, identity) }
            client = null
            when (outcome) {
                is PairingClient.Outcome.Failed -> fail(outcome.error)
                is PairingClient.Outcome.Paired -> finishPairing(outcome)
            }
        }
    }

    private fun finishPairing(paired: PairingClient.Outcome.Paired) {
        val done = Pairing.complete(this, paired)
        if (!done.stored) {
            phase = Phase.FAILED
            show(getString(R.string.pair_failed_title), getString(R.string.pair_error_storage))
            render()
            return
        }
        listening = true
        phase = Phase.PAIRED
        val detail = StringBuilder(getString(R.string.pair_done_detail))
        if (done.switchedToWifi) detail.append("\n\n").append(getString(R.string.pair_done_mode))
        done.blockedBySingleHost?.let {
            detail.append("\n\n").append(getString(R.string.pair_done_single, it))
        }
        show(
            if (paired.hostName.isEmpty()) getString(R.string.pair_done_title_unnamed)
            else getString(R.string.pair_done_title, paired.hostName),
            detail.toString()
        )
        link.setText("")
        render()
    }

    private fun fail(error: PairingError) {
        if (error == PairingError.CANCELLED) return
        phase = Phase.FAILED
        show(getString(R.string.pair_failed_title), getString(message(error)))
        render()
    }

    private fun message(error: PairingError): Int = when (error) {
        PairingError.NOT_A_CODE -> R.string.pair_error_not_a_code
        PairingError.CODE_VERSION -> R.string.pair_error_code_version
        PairingError.MALFORMED -> R.string.pair_error_malformed
        PairingError.EXPIRED -> R.string.pair_error_expired
        PairingError.UNREACHABLE -> R.string.pair_error_unreachable
        PairingError.NO_REPLY -> R.string.pair_error_no_reply
        PairingError.BAD_REPLY -> R.string.pair_error_bad_reply
        PairingError.HOST_UNVERIFIED -> R.string.pair_error_host_unverified
        PairingError.HOST_EXPIRED -> R.string.pair_error_host_expired
        PairingError.HOST_BAD_PROOF -> R.string.pair_error_host_bad_proof
        PairingError.HOST_USED -> R.string.pair_error_host_used
        PairingError.HOST_BUSY -> R.string.pair_error_host_busy
        PairingError.HOST_VERSION -> R.string.pair_error_host_version
        PairingError.HOST_REFUSED, PairingError.CANCELLED -> R.string.pair_error_host_refused
    }

    private fun show(title: String, detail: String) {
        findViewById<TextView>(R.id.pairStatus).text = title
        findViewById<TextView>(R.id.pairStatusDetail).text = detail
    }

    private fun render() {
        val scanning = phase == Phase.SCAN
        val working = phase == Phase.WORKING
        val paired = phase == Phase.PAIRED
        val failed = phase == Phase.FAILED

        visible(R.id.pairIntro, !paired)
        visible(R.id.pairScannerBox, scanning)
        visible(R.id.pairStatusBox, !scanning)
        visible(R.id.pairProgress, working)
        visible(R.id.pairStatusButtons, paired || failed)
        visible(R.id.pairOpen, paired)
        visible(R.id.pairDone, paired)
        visible(R.id.pairAgain, failed)
        visible(R.id.pairLinkBox, !paired)
        link.isEnabled = !working
        findViewById<View>(R.id.pairPaste).isEnabled = !working
        findViewById<View>(R.id.pairStart).isEnabled = !working

        // What the scanner area says while the camera is not showing.
        val granted = cameraGranted()
        val live = hasCamera() && granted && !cameraFailed
        cameraPanel.visibility = if (live) View.GONE else View.VISIBLE
        visible(R.id.pairScanHint, scanning && live)
        when {
            !hasCamera() -> {
                cameraNote.setText(R.string.pair_camera_none)
                cameraButton.visibility = View.GONE
            }
            granted -> {
                // Only reached when the camera failed to start.
                cameraNote.setText(R.string.pair_camera_error)
                cameraButton.visibility = View.GONE
            }
            cameraBlocked() -> {
                cameraNote.setText(R.string.pair_camera_denied)
                cameraButton.setText(R.string.pair_camera_settings)
                cameraButton.visibility = View.VISIBLE
            }
            else -> {
                cameraNote.setText(R.string.pair_camera_rationale)
                cameraButton.setText(R.string.pair_camera_allow)
                cameraButton.visibility = View.VISIBLE
            }
        }
        syncScanner(resumed)
    }

    private fun visible(id: Int, visible: Boolean) {
        findViewById<View>(id).visibility = if (visible) View.VISIBLE else View.GONE
    }

    private var resumed = false

    override fun onStart() {
        super.onStart()
        // Back on this screen after leaving it with the pairing done: listen again.
        if (phase == Phase.PAIRED) {
            SessionUi.ensureStarted(this)
            listening = true
        }
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        // Also the way back from Android's permission question and from app settings.
        render()
    }

    override fun onPause() {
        resumed = false
        syncScanner(false)
        super.onPause()
    }

    override fun onStop() {
        super.onStop()
        if (listening && !handedOver && !isChangingConfigurations) {
            SessionUi.release(this)
            listening = false
        }
    }

    override fun onDestroy() {
        client?.cancel()
        super.onDestroy()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putBoolean(KEY_CAMERA_ASKED, cameraAsked)
        super.onSaveInstanceState(outState)
    }

    private companion object {
        const val KEY_CAMERA_ASKED = "pair_camera_asked"
    }
}
