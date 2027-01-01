package expo.modules.ghostexnative

import java.io.File
import java.net.InetSocketAddress
import java.net.Socket

/** One dial as the phone makes it for a chat: connect, forward, first byte of an answer from the computer's server. */
private fun dial(host: String, port: Int, user: String, key: String, serverPort: Int): Pair<Double, Double> {
  val config = SshConfigRecord().also {
    it.host = host
    it.port = port
    it.username = user
    it.privateKey = key
  }
  openWithSignIn(config, serverPort)
  val connection = newConnection("bench", config)
  val startedAt = System.nanoTime()
  fun since() = (System.nanoTime() - startedAt) / 1e6
  try {
    connection.connect()
    val connected = since()
    val localPort = connection.startPortForward(serverPort, "127.0.0.1")
    Socket().use { socket ->
      socket.connect(InetSocketAddress("127.0.0.1", localPort))
      socket.soTimeout = 60_000
      socket.getOutputStream().write("GET / HTTP/1.0\r\n\r\n".toByteArray())
      check(socket.getInputStream().read() == 'H'.code) { "no answer through the forward" }
    }
    return connected to since()
  } finally {
    connection.closeQuietly()
  }
}

/** Arguments: host, SSH port, user, key file, server port, round trip in ms (0 when none was added), runs, case name. */
fun main(args: Array<String>) {
  val (host, port, user, keyFile, serverPort) = args
  val roundTrip = args[5].toDouble()
  val runs = args[6].toInt()
  val key = File(keyFile).readText()
  // It goes into format strings below, and a network with losses has a % in its name.
  val name = args[7].replace("%", "%%")
  fun one() = dial(host, port.toInt(), user, key, serverPort.toInt())
  // The first loads classes and compiles them; it is shown on its own, not counted.
  val first = one()
  var failed = 0
  val all = List(runs) {
    try {
      one()
    } catch (error: Exception) {
      failed++
      null
    }
  }.filterNotNull()
  fun line(what: String, times: List<Double>) {
    val sorted = times.sorted()
    if (sorted.isEmpty()) return println("MEASURE $VERSION ${args[7]} $what: no run succeeded, $failed failed")
    val median = sorted[sorted.size / 2]
    val slow = sorted[minOf(sorted.size - 1, (sorted.size * 0.95).toInt())]
    val trips = if (roundTrip > 0) " (%.1f round trips)".format(median / roundTrip) else ""
    println("MEASURE $VERSION $name $what: median %.0f ms%s, slowest 5%% %.0f ms, %d runs, %d failed".format(median, trips, slow, sorted.size, failed))
  }
  line("connected", all.map { it.first })
  line("first byte", all.map { it.second })
  println("MEASURE $VERSION $name first run of the process: %.0f ms".format(first.second))
  System.exit(0)
}
