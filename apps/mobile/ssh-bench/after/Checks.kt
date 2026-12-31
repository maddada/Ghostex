package expo.modules.ghostexnative

import android.content.Context
import java.io.File
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

private lateinit var host: String
private lateinit var folder: File
private lateinit var user: String
private var failures = 0

private const val SSH = 2222
private const val SSH_NO_CURVES = 2223
private const val SERVER = 8080
private const val NOTHING_LISTENS = 8081

private fun key(name: String) = File(folder, name).readText()

private fun config(port: Int = SSH, change: SshConfigRecord.() -> Unit = {}) = SshConfigRecord().also {
  it.host = host
  it.port = port
  it.username = user
  it.privateKey = key("ed25519")
  it.change()
}

private fun <T> SshConfigRecord.up(id: String = "checks", use: (GhostexSshConnection) -> T): T {
  val connection = newConnection(id, this)
  try {
    connection.connect()
    return use(connection)
  } finally {
    connection.closeQuietly()
  }
}

private fun answer(localPort: Int): String = Socket().use { socket ->
  socket.connect(InetSocketAddress("127.0.0.1", localPort))
  socket.soTimeout = 20_000
  socket.getOutputStream().write("GET / HTTP/1.0\r\n\r\n".toByteArray())
  socket.getInputStream().readBytes().toString(Charsets.UTF_8)
}

private fun code(work: () -> Unit): String = try {
  work()
  "none"
} catch (error: GhostexException) {
  error.errorCode
}

private fun expect(what: Any?, wanted: Any?) = check(what == wanted) { "got $what, wanted $wanted" }

private fun check(name: String, work: () -> Unit) {
  val startedAt = System.nanoTime()
  try {
    work()
    println("ok      $name (${(System.nanoTime() - startedAt) / 1_000_000} ms)")
  } catch (error: Throwable) {
    failures++
    println("FAILED  $name: $error")
    error.stackTrace.take(6).forEach { println("          $it") }
  }
}

private fun link(state: String) {
  // run.sh waits for this file and takes the cable out or puts it back.
  File(folder, "link").writeText(state)
  while (File(folder, "link").exists()) Thread.sleep(20)
}

private fun eventually(limitMs: Long, ok: () -> Boolean) {
  val end = System.nanoTime() + limitMs * 1_000_000
  while (!ok()) {
    check(System.nanoTime() < end) { "not within $limitMs ms" }
    Thread.sleep(20)
  }
}

/** The sign-in, the forwards and the endings against a real sshd. Arguments: host, folder with the keys, user name. */
fun main(args: Array<String>) {
  host = args[0]
  folder = File(args[1])
  user = args[2]
  val hello = "exec works"

  check("sshj still has the two fields the sign-in needs") { expect(GhostexSshSignIn.supported, true) }
  for (kind in listOf("ed25519", "ecdsa", "rsa", "locked")) {
    check("signs in with the $kind key") {
      config { privateKey = key(kind); if (kind == "locked") passphrase = "open" }.up { expect(it.exec("echo $hello", 10_000).stdout.trim(), hello) }
    }
  }
  check("a refused key goes on to the password, and a refused password is E_AUTH_FAILED") {
    val refused = config { privateKey = key("stranger"); password = "wrong" }
    expect(code { refused.up {} }, GhostexErrorCode.AUTH_FAILED)
  }
  check("a refused key alone is E_AUTH_FAILED, also with a forward sent along") {
    expect(code { config { privateKey = key("stranger"); openWithSignIn(this, SERVER) }.up {} }, GhostexErrorCode.AUTH_FAILED)
  }
  check("a wrong password is E_AUTH_FAILED") {
    expect(code { config { privateKey = null; password = "wrong" }.up {} }, GhostexErrorCode.AUTH_FAILED)
  }
  check("a wrong passphrase is E_AUTH_FAILED") {
    expect(code { config { privateKey = key("locked"); passphrase = "wrong" }.up {} }, GhostexErrorCode.AUTH_FAILED)
  }
  check("a computer that allows no curve still works") {
    config(SSH_NO_CURVES).up {
      expect(it.exec("echo $hello", 10_000).stdout.trim(), hello)
      check((it.dialSteps.report()["kex"] as String).startsWith("diffie-hellman")) { "used ${it.dialSteps.report()["kex"]}" }
    }
  }
  check("a changed host key is refused before anything of the sign-in is sent") {
    val store = GhostexHostKeyStore(Context())
    val trusted = store.savedFingerprint(host, SSH)!!
    store.saveFingerprint(host, SSH, "another")
    try {
      expect(code { config().up {} }, GhostexErrorCode.HOST_KEY_MISMATCH)
    } finally {
      store.saveFingerprint(host, SSH, trusted)
    }
  }
  check("the forward sent along answers, and a second connection through it too") {
    config { openWithSignIn(this, SERVER) }.up {
      val port = it.startPortForward(SERVER, "127.0.0.1")
      repeat(3) { check(answer(port).contains("200 OK")) { "no answer" } }
      expect(it.startPortForward(SERVER, "127.0.0.1"), port)
    }
  }
  check("a closed port sent along fails its forward, not the connect") {
    config { openWithSignIn(this, NOTHING_LISTENS) }.up {
      expect(code { it.startPortForward(NOTHING_LISTENS, "127.0.0.1") }, GhostexErrorCode.PORT_NOT_LISTENING)
      expect(it.exec("echo $hello", 10_000).stdout.trim(), hello)
    }
  }
  check("the report names every step") {
    config { openWithSignIn(this, SERVER) }.up {
      it.startPortForward(SERVER, "127.0.0.1")
      it.dialSteps.finish(GhostexDialSteps.OK)
      val report = it.dialSteps.report()
      @Suppress("UNCHECKED_CAST") val steps = report["steps"] as List<Map<String, Any?>>
      expect(steps.map { step -> step["name"] }.toSet(), setOf("ssh.tcp", "ssh.kex", "ssh.auth", "forward.open"))
      check(steps.all { step -> step["outcome"] == "ok" }) { "$steps" }
      expect(report["kex"], "ecdh-sha2-nistp256")
    }
  }
  check("several forwards at once") {
    config().up {
      val ports = java.util.Collections.synchronizedList(ArrayList<Int>())
      List(4) { _ -> thread { ports.add(it.startPortForward(SERVER, "127.0.0.1")) } }.forEach(Thread::join)
      expect(ports.toSet().size, 1)
      check(answer(ports.first()).contains("200 OK")) { "no answer" }
    }
  }

  check("calling off ends every step at once") {
    val silent = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
    val targets = mapOf(
      "TCP to an address nobody answers" to config { host = "10.255.255.1" },
      "a name lookup" to config { host = "nobody.bench.invalid" },
      "an SSH server that says nothing" to config { host = "127.0.0.1"; port = silent.localPort }
    )
    for ((name, target) in targets) {
      val connection = newConnection("cancel", target)
      var rejectedAt = 0L
      var endedAt = 0L
      connection.whenCancelled { rejectedAt = System.nanoTime() }
      val dial = thread {
        runCatching { connection.connect() }
        endedAt = System.nanoTime()
      }
      Thread.sleep(300)
      if (!dial.isAlive) continue
      val calledOffAt = System.nanoTime()
      connection.cancel()
      dial.join(2_000)
      check(!dial.isAlive) { "$name went on" }
      check(rejectedAt - calledOffAt < 50_000_000) { "$name: rejected after ${(rejectedAt - calledOffAt) / 1_000_000} ms" }
      check(endedAt - calledOffAt < 300_000_000) { "$name: ended after ${(endedAt - calledOffAt) / 1_000_000} ms" }
      @Suppress("UNCHECKED_CAST") val steps = connection.dialSteps.report()["steps"] as List<Map<String, Any?>>
      expect(steps.last()["outcome"], "cancelled")
      connection.closeQuietly()
    }
    silent.close()
  }

  // What waits for the computer inside sshj must wake too, or its thread stays for 30 s (closeQuietly).
  check("a dial ended at any moment comes back at once") {
    val slow = CopyOnWriteArrayList<Int>()
    val dials = (0..400 step 5).map { after ->
      thread {
        val connection = newConnection("ended-$after", config { privateKey = key("ed25519") })
        val dial = thread { runCatching { connection.connect() } }
        Thread.sleep(after.toLong())
        connection.cancel()
        connection.closeQuietly()
        dial.join(2_000)
        if (dial.isAlive) slow.add(after)
      }.also { Thread.sleep(10) }
    }
    dials.forEach { it.join() }
    check(slow.isEmpty()) { "still waiting 2 s after being ended at ${slow.sorted()} ms" }
  }

  check("a dead first address does not hold up the second") {
    val dead = InetAddress.getByName("10.255.255.1")
    val dial = GhostexTcpDial({ Socket() }, { listOf(dead, InetAddress.getByName(host)) })
    val startedAt = System.nanoTime()
    dial.connect("two-addresses", SSH, 8_000).use { expect(it.inetAddress.hostAddress, host) }
    val took = (System.nanoTime() - startedAt) / 1_000_000
    dial.leave()
    check(took < 1_200) { "took $took ms" }
  }
  tcpDialChecks(::check)
  check("a refused port is E_REFUSED at once") {
    val startedAt = System.nanoTime()
    expect(code { config(NOTHING_LISTENS).up {} }, GhostexErrorCode.REFUSED)
    check((System.nanoTime() - startedAt) / 1_000_000 < 2_000) { "slow" }
  }
  check("an address nobody answers is a timeout within the time given") {
    val startedAt = System.nanoTime()
    expect(code { config { host = "10.255.255.1"; dialTimeoutSec = 2 }.up {} }, GhostexErrorCode.TIMEOUT)
    val took = (System.nanoTime() - startedAt) / 1_000_000
    check(took in 1_900..2_400) { "took $took ms" }
  }

  check("a side dial takes the forwards over, with their phone ports") {
    val old = newConnection("pc", config())
    old.connect()
    val port = old.startPortForward(SERVER, "127.0.0.1")
    check(answer(port).contains("200 OK")) { "no answer before" }
    val next = newConnection("pc#2", config { dialFor = "pc"; openWithSignIn(this, SERVER) })
    next.connect()
    expect(next.isSideDial, true)
    val own = next.startPortForward(SERVER, "127.0.0.1")
    next.takeOver("pc", old)
    old.closeQuietly()
    expect(next.isSideDial, false)
    expect(next.machineId, "pc")
    expect(next.startPortForward(SERVER, "127.0.0.1"), port)
    check(answer(port).contains("200 OK")) { "no answer on the old port" }
    check(answer(own).contains("200 OK")) { "no answer on the dial's own port" }
    expect(code { old.startPortForward(SERVER, "127.0.0.1") }, GhostexErrorCode.NOT_CONNECTED)
    next.stopPortForward(SERVER)
    expect(next.listPortForwards().size, 0)
    next.closeQuietly()
  }

  check("an old connection that is kept finishes what is open on it") {
    val old = newConnection("pc", config())
    old.connect()
    val port = old.startPortForward(SERVER, "127.0.0.1")
    val asked = List(2) { Socket("127.0.0.1", port).apply { soTimeout = 20_000 } }
    asked.forEach { it.getOutputStream().write("GET / HTTP/1.0\r\n".toByteArray()) }
    var answered = ""
    val command = thread { answered = runCatching { old.exec("sleep 2; echo $hello", 10_000).stdout.trim() }.getOrElse { it.toString() } }
    Thread.sleep(1_000)
    val next = newConnection("pc#2", config { dialFor = "pc" })
    next.connect()
    next.takeOver("pc", old, "pc#3")
    expect(listOf(next.machineId, old.machineId, old.isConnected()), listOf("pc", "pc#3", true))
    expect(code { old.startPortForward(SERVER, "127.0.0.1") }, GhostexErrorCode.NOT_CONNECTED)
    expect(next.startPortForward(SERVER, "127.0.0.1"), port)
    check(answer(port).contains("200 OK")) { "no answer through the new connection" }
    // The forward is the new connection's: stopping it leaves the old one's answers alone.
    next.stopPortForward(SERVER)
    asked[0].getOutputStream().write("\r\n".toByteArray())
    check(asked[0].getInputStream().readBytes().toString(Charsets.UTF_8).contains("200 OK")) { "the answer was lost" }
    command.join()
    expect(answered, hello)
    old.closeQuietly()
    val endedAt = System.nanoTime()
    runCatching { asked[1].getInputStream().readBytes() }
    check((System.nanoTime() - endedAt) / 1_000_000 < 2_000) { "a connection outlived the one it ran through" }
    asked.forEach(Socket::close)
    check(answer(next.startPortForward(SERVER, "127.0.0.1")).contains("200 OK")) { "the new connection went too" }
    next.closeQuietly()
  }

  check("a ping measures the link, and a dead link is told within its limit and back") {
    val told = CopyOnWriteArrayList<Pair<Boolean, Long>>()
    val connection = GhostexSshConnection(Context(), "watched", config(), { _, silent, _ -> told.add(silent to System.nanoTime()) }) { _, _ -> }
    connection.connect()
    val trip = List(5) { connection.measureRoundTrip(5_000) }.min()
    check(trip < 400) { "ping took $trip ms" }
    connection.setInFront(true)
    Thread.sleep(6_500)
    expect(told.size, 0)
    link("out")
    val outAt = System.nanoTime()
    connection.checkLinkNow()
    eventually(3_000) { told.isNotEmpty() }
    val noticed = (told[0].second - outAt) / 1_000_000
    check(told[0].first && noticed in 900..2_000) { "told ${told[0].first} after $noticed ms" }
    expect(code { connection.measureRoundTrip(500) }, GhostexErrorCode.TIMEOUT)
    check(connection.isConnected()) { "a silent link was closed" }
    link("in")
    eventually(20_000) { told.size == 2 && !told[1].first }
    expect(connection.exec("echo $hello", 10_000).stdout.trim(), hello)
    connection.setInFront(false)
    connection.closeQuietly()
  }

  println(if (failures == 0) "ALL CHECKS PASSED" else "$failures CHECKS FAILED")
  System.exit(if (failures == 0) 0 else 1)
}
