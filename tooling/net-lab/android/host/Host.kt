/**
 * The phone's native side for the lab: the app's own `GhostexNativeModule` on a JVM, driven by JSON lines on stdin and
 * stdout. `{"id":1,"call":"connect","args":[…]}` is answered with `{"id":1,"ok":…}` or `{"id":1,"error":…,"code":…}`;
 * events come as `{"event":"onConnectionState","body":{…}}`. Lines with "lab" steer the phone itself.
 */
package netlab

import android.net.ConnectivityManager
import android.net.Network
import android.os.SystemClock
import dev.ghostex.tailcatbridge.Tailcatbridge
import expo.modules.ghostexnative.GhostexNativeModule
import expo.modules.ghostexnative.GhostexSshConnection
import expo.modules.ghostexnative.SshConfigRecord
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.Promise
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.LabFunction
import expo.modules.kotlin.modules.ModuleDefinitionData
import expo.modules.kotlin.records.Field
import expo.modules.kotlin.records.Record
import java.io.File
import java.io.PrintStream
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.reflect.KClass
import kotlin.reflect.KMutableProperty1
import kotlin.reflect.KType
import kotlin.reflect.full.createInstance
import kotlin.reflect.full.memberProperties
import kotlin.reflect.full.findAnnotation
import org.json.JSONArray
import org.json.JSONObject

private lateinit var out: PrintStream

/** What the app's module offers, once its script asked for it. */
@Volatile private var definition: ModuleDefinitionData? = null

private fun send(line: JSONObject) = synchronized(out) {
  out.println(line.toString())
  out.flush()
}

private fun toJson(value: Any?): Any = when (value) {
  null, is Unit -> JSONObject.NULL
  is Map<*, *> -> JSONObject().also { for ((key, item) in value) it.put(key.toString(), toJson(item)) }
  is Iterable<*> -> JSONArray().also { for (item in value) it.put(toJson(item)) }
  is Array<*> -> toJson(value.toList())
  is Number, is Boolean, is String -> value
  else -> value.toString()
}

private fun fromJson(value: Any?, type: KType): Any? {
  if (value == null || value == JSONObject.NULL) return null
  val kind = type.classifier as? KClass<*> ?: return value
  return when {
    kind == Int::class -> (value as Number).toInt()
    kind == Long::class -> (value as Number).toLong()
    kind == Double::class -> (value as Number).toDouble()
    kind == Float::class -> (value as Number).toFloat()
    value is JSONArray -> (0 until value.length()).map { fromJson(value.get(it), type.arguments[0].type!!) }
    value is JSONObject && Record::class.java.isAssignableFrom(kind.java) -> readRecord(value, kind)
    value is JSONObject -> value.keys().asSequence().associateWith { fromJson(value.get(it), type.arguments[1].type!!) }
    else -> value
  }
}

private fun readRecord(value: JSONObject, kind: KClass<*>): Any {
  val record = kind.createInstance()
  for (property in kind.memberProperties) {
    val field = property.findAnnotation<Field>() ?: continue
    val key = field.key.ifEmpty { property.name }
    if (!value.has(key)) continue
    @Suppress("UNCHECKED_CAST")
    (property as KMutableProperty1<Any, Any?>).set(record, fromJson(value.get(key), property.returnType))
  }
  return record
}

private class Reply(private val id: Any, private val send: (JSONObject) -> Unit = ::send) : Promise {
  private val settled = AtomicBoolean()

  override fun resolve(value: Any?) {
    if (settled.compareAndSet(false, true)) send(JSONObject().put("id", id).put("ok", toJson(value)))
  }

  override fun reject(code: String, message: String?, cause: Throwable?) {
    if (settled.compareAndSet(false, true)) send(JSONObject().put("id", id).put("error", message ?: code).put("code", code))
  }
}

private fun call(function: LabFunction, args: JSONArray, reply: Reply) {
  val takesPromise = function.args.lastOrNull()?.classifier == Promise::class
  try {
    val values = Array<Any?>(function.args.size) { index ->
      if (takesPromise && index == function.args.size - 1) reply else fromJson(args.opt(index), function.args[index])
    }
    val result = function.call(values)
    if (!takesPromise) reply.resolve(result)
  } catch (error: CodedException) {
    reply.reject(error)
  } catch (error: Throwable) {
    error.printStackTrace()
    reply.reject("ERR_UNEXPECTED", error.toString(), error)
  }
}

/** Android opened the app's screen, or it went out of sight. The app keeps that itself from 15.2 on (GhostexFront). */
private val front = runCatching { Class.forName("expo.modules.ghostexnative.GhostexFront") }.getOrNull()

private fun inFront(open: Boolean) {
  val kept = front?.getField("INSTANCE")?.get(null) ?: return
  if (open) front.getMethod("opened", Any::class.java, Long::class.java).invoke(kept, "screen", System.currentTimeMillis())
  else front.getMethod("closed", Any::class.java).invoke(kept, "screen")
}

/** Answers what JS waits for on a thread of its own; on the phone that is JS's own thread, which stands still meanwhile too. */
private fun answerNow(asks: String, answers: String, function: (String) -> LabFunction?) {
  val answer = File(answers).outputStream()
  Thread {
    File(asks).inputStream().bufferedReader().forEachLine { text ->
      val line = JSONObject(text)
      val name = line.getString("call")
      val reply = Reply(0) { answer.write("$it\n".toByteArray()) }
      function(name)?.let { call(it, line.getJSONArray("args"), reply) } ?: reply.reject("ERR_NO_FUNCTION", "GhostexNative has no function $name", null)
    }
  }.apply { isDaemon = true }.start()
}

/** A connection nobody listens to. From 15.2 on it reports one thing more, so its listeners are made to fit. */
private fun connection(context: LabContext, config: SshConfigRecord): GhostexSshConnection {
  val constructor = GhostexSshConnection::class.java.constructors.single()
  val listeners = constructor.parameterTypes.drop(3).map<Class<*>, Any> { type ->
    when (type.simpleName) {
      "Function2" -> { _: Any?, _: Any? -> }
      "Function3" -> { _: Any?, _: Any?, _: Any? -> }
      else -> error("net-lab: GhostexSshConnection takes a ${type.simpleName}")
    }
  }
  return constructor.newInstance(context, "warm-up", config, *listeners.toTypedArray()) as GhostexSshConnection
}

/** Loads and compiles the SSH code before the clock starts, as an installed Android app has it compiled ahead of time. */
private fun warmUp(context: LabContext, config: JSONObject, rounds: Int) {
  repeat(rounds) {
    val record = readRecord(config, SshConfigRecord::class) as SshConfigRecord
    val connection = connection(context, record)
    connection.connect()
    repeat(3) { connection.exec("true", 5_000, null) }
    connection.closeQuietly()
  }
}

fun main(args: Array<String>) {
  // Only answers go to stdout; whatever the libraries print goes to the log.
  out = PrintStream(java.io.FileOutputStream(java.io.FileDescriptor.out), false, "UTF-8")
  System.setOut(System.err)
  val context = LabContext(File(args[0]))
  val connectivity = ConnectivityManager.lab()
  var module: GhostexNativeModule? = null
  // Expo runs a module's async functions one after the other on its own queue; the synchronous ones run on JS's thread.
  val queue = Executors.newSingleThreadExecutor { Thread(it, "expo.modules.AsyncFunctionQueue").apply { isDaemon = true } }

  answerNow(args[1], args[2]) { name -> definition?.functions?.get(name) }
  send(JSONObject().put("event", "ready"))
  for (text in generateSequence(::readLine)) {
    val line = JSONObject(text)
    when (line.optString("lab")) {
      "" -> {
        val reply = Reply(line.get("id"))
        val name = line.getString("call")
        val function = definition?.functions?.get(name)
        val values = line.getJSONArray("args")
        when {
          function == null -> reply.reject("ERR_NO_FUNCTION", "GhostexNative has no function $name", null)
          function.async -> queue.execute { call(function, values, reply) }
          else -> call(function, values, reply)
        }
      }
      "bridge" -> Tailcatbridge.connectTo(line.getString("socket"))
      "warmUp" -> {
        try {
          warmUp(context, line.getJSONObject("config"), line.getInt("rounds"))
          send(JSONObject().put("event", "warm"))
        } catch (error: Throwable) {
          error.printStackTrace()
          send(JSONObject().put("event", "warm").put("error", error.toString()))
        }
      }
      "start" -> {
        val created = GhostexNativeModule()
        val app = AppContext(context)
        app.registry.modules.add(created)
        created.appContext = app
        created.emit = { name, body -> send(JSONObject().put("event", name).put("body", toJson(body))) }
        module = created
        definition = created.definition().also { it.onCreate?.invoke() }
        send(JSONObject().put("event", "started").put("functions", toJson(definition!!.functions.values.map { mapOf("name" to it.name, "async" to it.async) })))
      }
      "observe" -> {
        val event = line.getString("event")
        (if (line.getBoolean("on")) definition?.startObserving else definition?.stopObserving)?.get(event)?.invoke()
      }
      "network" -> {
        val network = Network(line.getString("name"), line.getString("address"), line.getString("transport"))
        if (line.getBoolean("up")) connectivity.labUp(network) else connectivity.labDown(network)
      }
      "front" -> inFront(line.getBoolean("open"))
      "slept" -> SystemClock.labSlept(line.getLong("ms"))
      "stop" -> {
        module = null
        break
      }
    }
  }
  Runtime.getRuntime().halt(0)
}
