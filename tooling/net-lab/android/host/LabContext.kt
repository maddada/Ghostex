package netlab

import android.content.Context
import android.content.ContextWrapper
import android.content.SharedPreferences
import java.io.File
import java.util.Properties

/** The app's Context: folders and preferences on disk, so they survive a cold start of the lab's phone. */
class LabContext(private val data: File) : ContextWrapper(null) {
  private val stores = HashMap<String, SharedPreferences>()

  override fun getApplicationContext(): Context = this
  override fun getPackageName() = "dev.ghostex.lab"
  override fun getFilesDir() = folder("files")
  override fun getNoBackupFilesDir() = folder("no_backup")
  override fun getCacheDir() = folder("cache")
  override fun getDir(name: String, mode: Int) = folder("app_$name")

  @Synchronized
  override fun getSharedPreferences(name: String, mode: Int): SharedPreferences =
    stores.getOrPut(name) { FilePreferences(File(folder("shared_prefs"), "$name.properties")) }

  private fun folder(name: String) = File(data, name).apply { mkdirs() }
}

private class FilePreferences(private val file: File) : SharedPreferences {
  private val values = Properties().apply { if (file.exists()) file.inputStream().use { load(it) } }

  @Synchronized override fun getAll(): Map<String, *> = values.entries.associate { it.key.toString() to it.value }
  @Synchronized override fun getString(key: String, fallback: String?): String? = values.getProperty(key) ?: fallback
  @Synchronized override fun getStringSet(key: String, fallback: Set<String>?): Set<String>? =
    values.getProperty(key)?.split('\n')?.toSet() ?: fallback
  override fun getInt(key: String, fallback: Int) = getString(key, null)?.toIntOrNull() ?: fallback
  override fun getLong(key: String, fallback: Long) = getString(key, null)?.toLongOrNull() ?: fallback
  override fun getFloat(key: String, fallback: Float) = getString(key, null)?.toFloatOrNull() ?: fallback
  override fun getBoolean(key: String, fallback: Boolean) = getString(key, null)?.toBooleanStrictOrNull() ?: fallback
  override fun contains(key: String) = getString(key, null) != null
  override fun registerOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener?) = Unit
  override fun unregisterOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener?) = Unit

  override fun edit() = object : SharedPreferences.Editor {
    private val changes = LinkedHashMap<String, String?>()
    private var clears = false

    private fun put(key: String, value: Any?) = apply { changes[key] = value?.toString() }
    override fun putString(key: String, value: String?) = put(key, value)
    override fun putStringSet(key: String, value: Set<String>?) = put(key, value?.joinToString("\n"))
    override fun putInt(key: String, value: Int) = put(key, value)
    override fun putLong(key: String, value: Long) = put(key, value)
    override fun putFloat(key: String, value: Float) = put(key, value)
    override fun putBoolean(key: String, value: Boolean) = put(key, value)
    override fun remove(key: String) = put(key, null)
    override fun clear() = apply { clears = true }
    override fun apply() { commit() }
    override fun commit(): Boolean = synchronized(this@FilePreferences) {
      if (clears) values.clear()
      for ((key, value) in changes) if (value == null) values.remove(key) else values.setProperty(key, value)
      file.outputStream().use { values.store(it, null) }
      true
    }
  }
}
