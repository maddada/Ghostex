package expo.modules.kotlin.viewevent

import kotlin.properties.ReadOnlyProperty
import kotlin.reflect.KProperty

fun interface ViewEventCallback<T> {
  operator fun invoke(arg: T)
}

class ViewEventDelegate<T> : ReadOnlyProperty<Any, ViewEventCallback<T>> {
  override fun getValue(thisRef: Any, property: KProperty<*>) = ViewEventCallback<T> { }
}

@JvmName("MapEventDispatcher")
fun EventDispatcher() = ViewEventDelegate<Map<String, Any>>()

fun <T> EventDispatcher() = ViewEventDelegate<T>()
