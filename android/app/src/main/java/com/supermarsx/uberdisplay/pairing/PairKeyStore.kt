package com.supermarsx.uberdisplay.pairing

import android.content.Context
import java.io.File
import java.io.IOException

/**
 * The key kept for each paired PC, by host id. One PC per line, `hostId<TAB>key in hex`, in a
 * file under the app's no-backup folder: private to the app, and left out of cloud backup
 * and device transfer, so a key never leaves the device it was made on. Keys are for later
 * authenticated connections; nothing sends them yet.
 */
class PairKeyStore(private val file: File) {
    /** The key for [hostId], or null when that PC is not paired. Ids compare without case. */
    fun get(hostId: String): ByteArray? = synchronized(LOCK) { load()[hostId.lowercase()] }

    fun has(hostId: String): Boolean = get(hostId) != null

    /** Stores [key], replacing an earlier pairing with the same PC. False if it could not be written. */
    fun put(hostId: String, key: ByteArray): Boolean = synchronized(LOCK) {
        val all = load()
        all[hostId.lowercase()] = key
        save(all)
    }

    fun remove(hostId: String): Boolean = synchronized(LOCK) {
        val all = load()
        if (all.remove(hostId.lowercase()) == null) true else save(all)
    }

    fun hostIds(): Set<String> = synchronized(LOCK) { load().keys.toSet() }

    private fun load(): LinkedHashMap<String, ByteArray> {
        val out = LinkedHashMap<String, ByteArray>()
        val text = try {
            if (file.exists()) file.readText(Charsets.UTF_8) else return out
        } catch (_: IOException) {
            return out
        }
        for (line in text.lines()) {
            val parts = line.split('\t')
            if (parts.size != 2 || !isId(parts[0])) continue
            out[parts[0]] = unhex(parts[1]) ?: continue
        }
        return out
    }

    private fun save(all: Map<String, ByteArray>): Boolean {
        val text = all.entries.joinToString("") { it.key + "\t" + hex(it.value) + "\n" }
        val temp = File(file.parentFile, file.name + ".tmp")
        return try {
            file.parentFile?.mkdirs()
            temp.writeText(text, Charsets.UTF_8)
            if (!temp.renameTo(file)) {
                // Some file systems will not rename over an existing file.
                file.delete()
                if (!temp.renameTo(file)) throw IOException("rename")
            }
            true
        } catch (_: IOException) {
            temp.delete()
            false
        }
    }

    companion object {
        private val LOCK = Any()
        private const val FILE_NAME = "pair_keys"

        fun of(context: Context): PairKeyStore =
            PairKeyStore(File(context.applicationContext.noBackupFilesDir, FILE_NAME))

        private fun isId(text: String) =
            text.length == PairingCode.HOST_ID_CHARS && text.all { it in '0'..'9' || it in 'a'..'f' }

        private fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it.toInt() and 0xFF) }

        private fun unhex(text: String): ByteArray? {
            if (text.isEmpty() || text.length % 2 != 0) return null
            val out = ByteArray(text.length / 2)
            for (i in out.indices) {
                val hi = Character.digit(text[i * 2], 16)
                val lo = Character.digit(text[i * 2 + 1], 16)
                if (hi < 0 || lo < 0) return null
                out[i] = ((hi shl 4) or lo).toByte()
            }
            return out
        }
    }
}
