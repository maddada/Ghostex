/**
 * Just enough of Expo's module language for `GhostexNativeModule.kt` to compile and run unchanged on a plain JVM.
 * The real one needs an Android runtime. Kept: names, argument types, promises, events and "somebody listens now".
 * Every async function runs on one thread, in order, as Expo's `AsyncFunctionQueue` does.
 */
@file:Suppress("UNUSED_PARAMETER", "unused")

package expo.modules.kotlin.modules

import android.content.Intent
import expo.modules.kotlin.AppContext
import kotlin.reflect.KClass
import kotlin.reflect.KType
import kotlin.reflect.typeOf

class LabFunction(val name: String, val async: Boolean, val args: List<KType>, val call: (Array<Any?>) -> Any?)

class ModuleDefinitionData {
  var name = ""
  val functions = LinkedHashMap<String, LabFunction>()
  val startObserving = HashMap<String, () -> Unit>()
  val stopObserving = HashMap<String, () -> Unit>()
  var onCreate: (() -> Unit)? = null
  var onDestroy: (() -> Unit)? = null
}

abstract class Module {
  var emit: (String, Any?) -> Unit = { _, _ -> }
  lateinit var appContext: AppContext
  abstract fun definition(): ModuleDefinitionData
  fun sendEvent(name: String, body: Map<String, Any?> = emptyMap()) = emit(name, body)
}

class ViewDefinitionBuilder {
  fun Events(vararg names: String) = Unit
  inline fun <reified V, reified P> Prop(name: String, noinline body: (V, P) -> Unit) = Unit
  inline fun <reified V> OnViewDestroys(noinline body: (V) -> Unit) = Unit
  inline fun <reified V> OnViewDidUpdateProps(noinline body: (V) -> Unit) = Unit
}

class ModuleDefinitionBuilder {
  val data = ModuleDefinitionData()

  fun Name(name: String) { data.name = name }
  fun Events(vararg names: String) = Unit
  fun OnCreate(body: () -> Unit) { data.onCreate = body }
  fun OnDestroy(body: () -> Unit) { data.onDestroy = body }
  fun OnNewIntent(body: (Intent) -> Unit) = Unit
  fun OnActivityEntersForeground(body: () -> Unit) = Unit
  fun OnActivityEntersBackground(body: () -> Unit) = Unit
  fun OnActivityDestroys(body: () -> Unit) = Unit
  fun OnStartObserving(event: String, body: () -> Unit) { data.startObserving[event] = body }
  fun OnStopObserving(event: String, body: () -> Unit) { data.stopObserving[event] = body }
  fun Constants(vararg pairs: Pair<String, Any?>) = Unit
  fun View(view: KClass<*>, body: ViewDefinitionBuilder.() -> Unit) = Unit

  fun add(name: String, async: Boolean, args: List<KType>, call: (Array<Any?>) -> Any?) {
    data.functions[name] = LabFunction(name, async, args, call)
  }

  // As in Expo: without this one a body that takes nothing would fit two of the others.
  @JvmName("FunctionWithoutArgs")
  inline fun Function(name: String, crossinline body: () -> Any?) = add(name, false, listOf()) { body() }
  inline fun <reified R> Function(name: String, crossinline body: () -> R) = add(name, false, listOf()) { body() }
  inline fun <reified R, reified A> Function(name: String, crossinline body: (A) -> R) =
    add(name, false, listOf(typeOf<A>())) { body(it[0] as A) }
  inline fun <reified R, reified A, reified B> Function(name: String, crossinline body: (A, B) -> R) =
    add(name, false, listOf(typeOf<A>(), typeOf<B>())) { body(it[0] as A, it[1] as B) }
  inline fun <reified R, reified A, reified B, reified C> Function(name: String, crossinline body: (A, B, C) -> R) =
    add(name, false, listOf(typeOf<A>(), typeOf<B>(), typeOf<C>())) { body(it[0] as A, it[1] as B, it[2] as C) }

  @JvmName("AsyncFunctionWithoutArgs")
  inline fun AsyncFunction(name: String, crossinline body: () -> Any?) = add(name, true, listOf()) { body() }
  inline fun <reified R> AsyncFunction(name: String, crossinline body: () -> R) = add(name, true, listOf()) { body() }
  inline fun <reified R, reified A> AsyncFunction(name: String, crossinline body: (A) -> R) =
    add(name, true, listOf(typeOf<A>())) { body(it[0] as A) }
  inline fun <reified R, reified A, reified B> AsyncFunction(name: String, crossinline body: (A, B) -> R) =
    add(name, true, listOf(typeOf<A>(), typeOf<B>())) { body(it[0] as A, it[1] as B) }
  inline fun <reified R, reified A, reified B, reified C> AsyncFunction(name: String, crossinline body: (A, B, C) -> R) =
    add(name, true, listOf(typeOf<A>(), typeOf<B>(), typeOf<C>())) { body(it[0] as A, it[1] as B, it[2] as C) }
  inline fun <reified R, reified A, reified B, reified C, reified D> AsyncFunction(
    name: String, crossinline body: (A, B, C, D) -> R
  ) = add(name, true, listOf(typeOf<A>(), typeOf<B>(), typeOf<C>(), typeOf<D>())) {
    body(it[0] as A, it[1] as B, it[2] as C, it[3] as D)
  }
  inline fun <reified R, reified A, reified B, reified C, reified D, reified E> AsyncFunction(
    name: String, crossinline body: (A, B, C, D, E) -> R
  ) = add(name, true, listOf(typeOf<A>(), typeOf<B>(), typeOf<C>(), typeOf<D>(), typeOf<E>())) {
    body(it[0] as A, it[1] as B, it[2] as C, it[3] as D, it[4] as E)
  }
  inline fun <reified R, reified A, reified B, reified C, reified D, reified E, reified F> AsyncFunction(
    name: String, crossinline body: (A, B, C, D, E, F) -> R
  ) = add(name, true, listOf(typeOf<A>(), typeOf<B>(), typeOf<C>(), typeOf<D>(), typeOf<E>(), typeOf<F>())) {
    body(it[0] as A, it[1] as B, it[2] as C, it[3] as D, it[4] as E, it[5] as F)
  }
}

inline fun Module.ModuleDefinition(block: ModuleDefinitionBuilder.() -> Unit): ModuleDefinitionData =
  ModuleDefinitionBuilder().apply(block).data
