/** The Expo types the native module names, without Expo. See ExpoModule.kt. */
@file:Suppress("UNUSED_PARAMETER", "unused")

package expo.modules.kotlin

import android.app.Activity
import android.content.Context
import android.view.View
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module

interface Promise {
  fun resolve(value: Any?)
  fun reject(code: String, message: String?, cause: Throwable?)
  fun reject(exception: CodedException) = reject(exception.code, exception.message, exception.cause)
}

class ModuleRegistry {
  val modules = ArrayList<Module>()
  inline fun <reified T : Module> getModule(): T? = modules.filterIsInstance<T>().firstOrNull()
}

class AppContext(val reactContext: Context?) {
  val registry = ModuleRegistry()
  val currentActivity: Activity? = null
  fun <T : View> findView(viewTag: Int): T? = null
}
