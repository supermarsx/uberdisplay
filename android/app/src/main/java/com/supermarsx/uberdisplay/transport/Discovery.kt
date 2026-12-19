package com.supermarsx.uberdisplay.transport

/**
 * Network discovery: while this device listens on a network, it can announce itself with
 * DNS-SD so UberDisplay Host lists it without anyone typing an address. This object holds
 * the contract (service type, TXT records, limits), the decision of when to announce, and
 * the current [state]; [DiscoveryAdvertiser] does the registering. No Android types here.
 *
 * Off unless the user switches it on: the announcement carries this device's name and model.
 */
object Discovery {
    /** DNS-SD service type, as in spec.md 8.1 "Network discovery". */
    const val SERVICE_TYPE = "_uberdisplay._tcp"

    /** Preference key of "Announce this device on the network"; false unless stored. */
    const val KEY_ENABLED = "discovery_enabled"

    /** The handshake version, sent as TXT `proto`. */
    const val PROTO = "4"

    /** A DNS label holds at most 63 bytes, and the service name is one label. */
    const val MAX_SERVICE_NAME_BYTES = 63

    /** One TXT entry is `key=value` behind a single length byte. */
    const val MAX_TXT_ENTRY_BYTES = 255

    /** Used when the device has neither a name nor a model to give. */
    const val FALLBACK_NAME = "UberDisplay"

    enum class Reason {
        /** The setting is off. */
        OFF,

        /** Nothing is listening for a PC. */
        NOT_LISTENING,

        /** USB is chosen with debugging or direct mode, where no network is involved. */
        USB_CABLE,

        /** There is no network address a PC could reach. */
        NO_NETWORK,

        /** Asked the system to announce; no answer yet. */
        STARTING,

        /** The system refused; it is tried again after a pause. */
        FAILED,

        ANNOUNCED
    }

    /** What discovery is doing right now, for Home and for diagnostics. */
    data class State(
        val enabled: Boolean = false,
        val announced: Boolean = false,
        /** Why it is or is not announced. */
        val reason: Reason = Reason.OFF,
        /** The name on the network, as the system reported it (it may add " (2)"); empty unless announced. */
        val serviceName: String = "",
        /** The announced port; 0 unless announced. */
        val port: Int = 0,
        /** The system's error code when [reason] is [Reason.FAILED], else 0. */
        val errorCode: Int = 0
    )

    @Volatile
    var state: State = State()
        internal set

    /** Everything the decision depends on. */
    data class Inputs(
        val enabled: Boolean,
        /** The TCP listener is running. */
        val listening: Boolean,
        val usbMode: Boolean,
        /** [ConnectionSettings.USB_ADB], [ConnectionSettings.USB_ACCESSORY] or [ConnectionSettings.USB_TETHER]. */
        val usbKind: String,
        /** The port the listener is really on. */
        val port: Int,
        /** 32 hex digits, the `deviceId` of `DeviceInfo`. */
        val deviceIdHex: String,
        /** The friendly name; may be empty. */
        val name: String,
        val model: String,
        val version: String,
        /** The addresses a PC can reach, in a fixed order; empty when there are none. */
        val network: String
    )

    /** One announcement. Two that differ in anything need a new registration. */
    data class Advert(
        val serviceName: String,
        val port: Int,
        val txt: Map<String, String>,
        val network: String
    )

    enum class Action { NONE, REGISTER, UNREGISTER, REREGISTER }

    /** Why nothing should be announced for [inputs], or null when it should be. */
    fun blocker(inputs: Inputs): Reason? = when {
        !inputs.enabled -> Reason.OFF
        // Debugging and direct USB reach this device through the cable alone. Tethering is a
        // network of its own, so it counts like Wi-Fi and Ethernet.
        inputs.usbMode && inputs.usbKind != ConnectionSettings.USB_TETHER &&
            inputs.usbKind != ConnectionSettings.USB_AUTO -> Reason.USB_CABLE
        !inputs.listening || inputs.port !in 1..65535 -> Reason.NOT_LISTENING
        inputs.network.isBlank() -> Reason.NO_NETWORK
        else -> null
    }

    /** What should be announced for [inputs], or null for nothing. */
    fun wanted(inputs: Inputs): Advert? {
        if (blocker(inputs) != null) return null
        return Advert(
            serviceName = serviceName(inputs.name, inputs.model),
            port = inputs.port,
            txt = txtRecords(inputs.deviceIdHex, inputs.name, inputs.model, inputs.version),
            network = inputs.network
        )
    }

    /** How to get from the registration in place ([current]) to the one [wanted]. */
    fun action(current: Advert?, wanted: Advert?): Action = when {
        current == wanted -> Action.NONE
        current == null -> Action.REGISTER
        wanted == null -> Action.UNREGISTER
        // Name, port, TXT or network changed.
        else -> Action.REREGISTER
    }

    /** The device name, else the model, else [FALLBACK_NAME]; at most 63 bytes of UTF-8. */
    fun serviceName(name: String, model: String): String {
        val wanted = clean(name).ifEmpty { clean(model) }.ifEmpty { FALLBACK_NAME }
        return clip(wanted, MAX_SERVICE_NAME_BYTES).ifEmpty { FALLBACK_NAME }
    }

    /**
     * The TXT entries in the order they are sent: `id`, `name`, `model`, `ver`, `proto`.
     * `name` is what the PC should call this device: the friendly name, else the model.
     * Each value is cut so that `key=value` fits in 255 bytes.
     */
    fun txtRecords(deviceIdHex: String, name: String, model: String, version: String): Map<String, String> {
        val out = LinkedHashMap<String, String>()
        fun put(key: String, value: String) {
            out[key] = clip(clean(value), MAX_TXT_ENTRY_BYTES - key.length - 1)
        }
        put("id", deviceIdHex.lowercase())
        put("name", clean(name).ifEmpty { clean(model) })
        put("model", model)
        put("ver", version)
        put("proto", PROTO)
        return out
    }

    /** One line, no control characters, no space at either end. */
    fun clean(text: String): String =
        text.map { if (it.isISOControl()) ' ' else it }.joinToString("").trim()

    /** [text] cut to at most [maxBytes] of UTF-8 without splitting a character. */
    fun clip(text: String, maxBytes: Int): String {
        if (maxBytes <= 0) return ""
        if (text.toByteArray(Charsets.UTF_8).size <= maxBytes) return text
        val out = StringBuilder()
        var used = 0
        var i = 0
        while (i < text.length) {
            val codePoint = text.codePointAt(i)
            val size = when {
                codePoint < 0x80 -> 1
                codePoint < 0x800 -> 2
                codePoint < 0x10000 -> 3
                else -> 4
            }
            if (used + size > maxBytes) break
            out.appendCodePoint(codePoint)
            used += size
            i += Character.charCount(codePoint)
        }
        return out.toString().trimEnd()
    }
}
