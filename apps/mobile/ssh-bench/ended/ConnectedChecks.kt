package expo.modules.ghostexnative

import android.content.Context
import java.io.File
import java.net.Socket
import java.util.concurrent.Callable
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import kotlin.concurrent.thread
import net.schmizz.sshj.SSHClient
import net.schmizz.sshj.common.DisconnectReason
import net.schmizz.sshj.common.Message
import net.schmizz.sshj.common.SSHPacket
import net.schmizz.sshj.transport.DisconnectListener
import net.schmizz.sshj.transport.TransportException

/**
 * How long `isConnected`, stopping a port and a change of connection take while a connection is stuck, silent or ends,
 * against a real sshd. The app does them on the one thread all short native calls share, and under the module's own lock
 * (GhostexNativeModule.kt), which the listener for a connection's end takes as well. Arguments: port, private key, user
 * name, the sshd's pid.
 */
object ConnectedChecks {
  private lateinit var config: SshConfigRecord
  private var sshd = 0L

  /** What the module does with a connection. */
  private class Module {
    val lock = Any()
    /** The listener was told that the connection ends. */
    val told = CountDownLatch(1)
    val connection = GhostexSshConnection(Context(), "one", config, { _, _, _ -> }) { dead, _ ->
      told.countDown()
      synchronized(lock) {}
      dead.abortTransport()
      background { dead.closeQuietly() }
    }

    init {
      connection.connect()
      check(connection.isConnected()) { "not connected after the sign-in" }
    }

    val ssh = GhostexSshConnection::class.java.getDeclaredField("client").apply { isAccessible = true }.get(connection) as SSHClient
    val socket: Socket = ssh.socket

    /** The computer reads nothing any more and says nothing. */
    fun stopComputer() =
      ProcessHandle.of(sshd).get().descendants().forEach { ProcessBuilder("kill", "-STOP", "${it.pid()}").start().waitFor() }

    /** As [stopComputer], and one thread is stuck in writing. */
    fun stuck() = apply {
      stopComputer()
      val written = AtomicInteger()
      background { runCatching { while (true) { ssh.transport.write(SSHPacket(Message.IGNORE).putBytes(ByteArray(30_000))); written.incrementAndGet() } } }
      var before = -1
      while (written.get() == 0 || written.get() != before) {
        before = written.get()
        Thread.sleep(300)
      }
    }

    /** The longest `isConnected` of the next [ms], in ms; one that is still out counts as long as it is out. */
    fun longest(ms: Long): Long {
      val longest = AtomicLong()
      val askedAt = AtomicLong()
      val end = System.nanoTime() + ms * 1_000_000
      background {
        while (System.nanoTime() < end) {
          val from = System.nanoTime()
          askedAt.set(from)
          connection.isConnected()
          askedAt.set(0)
          longest.accumulateAndGet(System.nanoTime() - from) { a, b -> maxOf(a, b) }
          Thread.sleep(2)
        }
      }
      Thread.sleep(ms)
      val out = askedAt.get().let { if (it == 0L) 0L else System.nanoTime() - it }
      return maxOf(longest.get(), out) / 1_000_000
    }

    /** Opens a connection through the port, as the chat or a page does, and has it answered. */
    fun page(): Socket = Socket("127.0.0.1", connection.listPortForwards().single().second).also {
      check(it.getInputStream().read() == 'S'.code) { "the port does not lead to the sshd" }
    }

    /** How many channels sshj holds open. */
    fun channels(): Int =
      (ssh.connection.javaClass.getDeclaredField("channels").apply { isAccessible = true }.get(ssh.connection) as Map<*, *>).size

    fun end() {
      runCatching { socket.close() }
      ProcessHandle.of(sshd).get().descendants().forEach { it.destroyForcibly() }
    }
  }

  private fun background(work: () -> Unit) = thread(isDaemon = true, block = work)

  private fun atOnce(what: String, work: () -> Unit) {
    var error: Throwable? = null
    val from = System.nanoTime()
    background { error = runCatching(work).exceptionOrNull() }.join(5_000)
    val ms = (System.nanoTime() - from) / 1_000_000
    println("        $what took $ms ms")
    // Closing a channel waits 30 s for a computer that has gone silent.
    check(ms < 2_000) { "$what took $ms ms" }
    error?.let { throw it }
  }

  /** What sshj's keep-alive does when the computer has not answered it. */
  private fun Module.keepAliveGivesUp() =
    background { ssh.transport.die(TransportException(DisconnectReason.CONNECTION_LOST, "no keep-alive answer")) }

  private fun answersAtOnce(ms: Long) {
    println("        the longest took $ms ms")
    check(ms < 100) { "isConnected took $ms ms" }
  }

  @JvmStatic
  fun main(args: Array<String>) {
    sshd = args[3].toLong()
    config = SshConfigRecord().also {
      it.host = "127.0.0.1"
      it.port = args[0].toInt()
      it.username = args[2]
      it.privateKey = File(args[1]).readText()
    }
    var failed = 0
    fun case(name: String, work: (Module) -> Unit) {
      val module = runCatching { Module() }.getOrElse {
        println("NO CONNECTION  $name: $it")
        kotlin.system.exitProcess(4)
      }
      val error = runCatching { work(module) }.exceptionOrNull()
      module.end()
      if (error != null) failed++
      println(if (error == null) "ok      $name" else "FAILED  $name: $error")
    }
    case("a thread is stuck in writing, nobody ends the connection") { answersAtOnce(it.stuck().longest(500)) }
    case("the same, and the keep-alive gives up") { module ->
      module.stuck().keepAliveGivesUp()
      answersAtOnce(module.longest(1_500))
      check(!module.connection.isConnected()) { "still connected" }
    }
    case("the same, and the app closes the connection") { module ->
      module.stuck()
      background { module.connection.closeQuietly() }
      answersAtOnce(module.longest(1_500))
      check(!module.connection.isConnected()) { "still connected" }
    }
    case("sshj alone, without our listener: the keep-alive gives up while a thread is stuck") { module ->
      module.stuck().ssh.transport.disconnectListener = DisconnectListener { _, _ -> }
      module.keepAliveGivesUp()
      answersAtOnce(module.longest(1_500))
    }
    case("the connection ends while somebody asks under the module's lock") { module ->
      val asked = CountDownLatch(1)
      val holds = CountDownLatch(1)
      val asker = background {
        synchronized(module.lock) {
          holds.countDown()
          module.told.await()
          module.connection.isConnected()
          asked.countDown()
        }
      }
      holds.await()
      module.end()
      asker.join(3_000)
      check(asked.count == 0L) { "both still wait for each other after 3 s" }
    }
    case("sshj is through with ending a connection while somebody holds the module's lock") { module ->
      synchronized(module.lock) {
        module.end()
        val through = background { while (module.ssh.isConnected) Thread.sleep(5) }
        through.join(3_000)
        check(!through.isAlive) { "sshj still holds its lock after 3 s" }
      }
    }
    case("the connection ends while a port with a silent computer is stopped under the module's lock") { module ->
      module.connection.startPortForward(config.port, "127.0.0.1")
      module.stopComputer()
      val stops = background { synchronized(module.lock) { module.connection.stopPortForward(config.port) } }
      Thread.sleep(500)
      module.end()
      stops.join(3_000)
      check(!stops.isAlive) { "still waits after 3 s" }
      // The channels may close on a thread of their own, which must not wait any longer either.
      val closed = background { while (Thread.getAllStackTraces().keys.any { it.name == "GhostexPortForward-close" }) Thread.sleep(20) }
      closed.join(3_000)
      check(!closed.isAlive) { "the channel still waits for its close after 3 s" }
    }
    case("a port is stopped on a connection that went silent") { module ->
      module.connection.startPortForward(config.port, "127.0.0.1")
      module.stopComputer()
      atOnce("stopPortForward") { module.connection.stopPortForward(config.port) }
    }
    case("the chat stops its port on the silent connection, and another one takes over") { module ->
      module.connection.startPortForward(config.port, "127.0.0.1")
      module.page()
      val next = Module()
      val other = Module()
      module.stopComputer()
      background { module.connection.stopPortForward(config.port) }
      Thread.sleep(100)
      // As switchConnection does it, on the one thread all short calls of the app share.
      val queue = Executors.newSingleThreadExecutor { work -> Thread(work).apply { isDaemon = true } }
      atOnce("the swap, and isConnected of another computer behind it,") {
        val swap = queue.submit {
          synchronized(module.lock) {
            check(next.connection.isConnected() && module.connection.isConnected()) { "one of the two is not connected" }
            next.connection.takeOver("one", module.connection, "one#kept")
          }
        }
        check(queue.submit(Callable { other.connection.isConnected() }).get()) { "the other computer is not connected" }
        swap.get()
      }
    }
    case("a second swap right behind the first, with a channel nobody used") { module ->
      val second = Module()
      val third = Module()
      module.connection.startPortForward(config.port, "127.0.0.1")
      second.connection.startPortForward(config.port, "127.0.0.1")
      // From here on the second one's own listener stands beside the port's, its channel still waiting for a first use.
      second.connection.takeOver("one", module.connection, "one#kept")
      module.stopComputer()
      atOnce("the second swap") { third.connection.takeOver("one", second.connection, "one#second") }
    }
    case("a stopped port leaves no channel behind on a connection that answers") { module ->
      module.connection.startPortForward(config.port, "127.0.0.1")
      val page = module.page()
      module.connection.stopPortForward(config.port)
      check(runCatching { page.getInputStream().readBytes() }.isFailure || page.getInputStream().read() == -1) { "the page's socket stayed open" }
      val until = System.nanoTime() + 2_000_000_000
      while (module.channels() > 0 && System.nanoTime() < until) Thread.sleep(20)
      check(module.channels() == 0) { "${module.channels()} channels stayed open" }
    }
    case("a computer that ends the connection is not connected any more") { module ->
      module.end()
      module.told.await()
      check(!module.connection.isConnected()) { "still connected" }
    }
    case("nor is one the app closed") { module ->
      module.connection.closeQuietly()
      check(!module.connection.isConnected()) { "still connected" }
    }
    println("$failed failed")
    kotlin.system.exitProcess(if (failed > 0) 1 else 0)
  }
}
