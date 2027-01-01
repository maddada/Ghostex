package expo.modules.ghostexnative

import java.net.ConnectException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketAddress
import java.net.SocketException
import java.net.SocketTimeoutException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/** What becomes of a try, from the moment it left. */
private sealed interface Fate
/** Its first packet got lost. The system's own repeats are left out, so only a further try can get through. */
private data object Lost : Fate
private class Answers(val afterMs: Long) : Fate
private class Refuses(val afterMs: Long) : Fate

/** Computers that exist only here: [fate] says what becomes of a try at an address, by the time since the dial began. */
private class Computers(private val fate: (InetAddress, Long) -> Fate) {
  val tries = CopyOnWriteArrayList<InetAddress>()
  val open = CopyOnWriteArrayList<Socket>()
  @Volatile var mostOpen = 0
  private val from = System.nanoTime()

  fun ms() = (System.nanoTime() - from) / 1_000_000

  inner class Try : Socket() {
    private val closed = CountDownLatch(1)

    override fun connect(endpoint: SocketAddress, timeout: Int) {
      val address = (endpoint as InetSocketAddress).address
      tries.add(address)
      open.add(this)
      mostOpen = maxOf(mostOpen, open.size)
      when (val fate = fate(address, ms())) {
        is Lost -> {
          pass(timeout.toLong())
          throw SocketTimeoutException("connect timed out")
        }
        is Answers -> pass(fate.afterMs)
        is Refuses -> {
          pass(fate.afterMs)
          throw ConnectException("Connection refused")
        }
      }
    }

    private fun pass(ms: Long) {
      if (closed.await(ms, TimeUnit.MILLISECONDS)) throw SocketException("Socket closed")
    }

    override fun close() {
      open.remove(this)
      closed.countDown()
    }
  }

  fun dial(vararg addresses: InetAddress, askAgainMs: Long = 500) =
    GhostexTcpDial({ Try() }, { addresses.toList() }, askAgainMs).also(dialled::add)

  /** Waits until [at], in ms since this computer is there. */
  fun until(at: Long) = Thread.sleep((at - ms()).coerceAtLeast(0))
}

/** Every dial of a case: the connections they made keep their place at the computer until they leave it. */
private val dialled = CopyOnWriteArrayList<GhostexTcpDial>()

private val pc = InetAddress.getByName("100.64.0.1")
private val other = InetAddress.getByName("100.64.0.2")

/** The dial reads its clock in whole milliseconds, so a wait can end up to one of them early. */
private fun took(ms: Long, wanted: LongRange) = check(ms in wanted.first - 1..wanted.last) { "took $ms ms, wanted $wanted" }

internal fun tcpDialChecks(given: (String, () -> Unit) -> Unit) {
  fun case(name: String, work: () -> Unit) = given(name) {
    try {
      work()
    } finally {
      dialled.onEach(GhostexTcpDial::leave).clear()
    }
  }
  case("a computer that hears nothing for 1.7 s is reached with the next request") {
    val computers = Computers { _, at -> if (at < 1_700) Lost else Answers(20) }
    computers.dial(pc).connect("pc", 22, 8_000)
    took(computers.ms(), 2_000L..2_300L)
    check(computers.open.size == 1) { "${computers.open.size} tries are left open" }
  }
  case("on a very slow link the first try stays and wins, with at most four open") {
    val computers = Computers { _, _ -> Answers(3_200) }
    computers.dial(pc).connect("pc", 22, 8_000)
    took(computers.ms(), 3_200L..3_450L)
    check(computers.mostOpen == 4) { "${computers.mostOpen} were open at once" }
    check(computers.open.size == 1) { "${computers.open.size} tries are left open" }
  }
  case("a refusal ends the dial although earlier tries got lost") {
    val computers = Computers { _, at -> if (at < 700) Lost else Refuses(20) }
    val error = runCatching { computers.dial(pc).connect("pc", 22, 8_000) }.exceptionOrNull()
    check(error is ConnectException) { "ended with $error" }
    took(computers.ms(), 1_000L..1_300L)
    check(computers.open.isEmpty()) { "${computers.open.size} tries are left open" }
  }
  case("an address that refuses is asked once, the silent one beside it again") {
    val computers = Computers { address, at -> if (address == pc) Refuses(5) else if (at < 700) Lost else Answers(20) }
    val socket = computers.dial(pc, other).connect("pc", 22, 8_000)
    took(computers.ms(), 1_000L..1_300L)
    check(socket in computers.open) { "the connection was closed" }
    check(computers.tries.count { it == pc } == 1) { "asked ${computers.tries}" }
  }
  case("a silent computer is asked for 5 s, with at most four tries open, and the dial takes no longer than it may") {
    val computers = Computers { _, _ -> Lost }
    val error = runCatching { computers.dial(pc).connect("pc", 22, 6_500) }.exceptionOrNull()
    check(error is SocketTimeoutException) { "ended with $error" }
    took(computers.ms(), 6_500L..6_900L)
    check(computers.tries.size == 10) { "${computers.tries.size} tries" }
    check(computers.mostOpen == 4) { "${computers.mostOpen} were open at once" }
    check(computers.open.isEmpty()) { "${computers.open.size} tries are left open" }
  }
  case("a dial called off with several tries open ends at once") {
    val computers = Computers { _, _ -> Lost }
    val dial = computers.dial(pc)
    thread { Thread.sleep(1_200); dial.cancel() }
    val error = runCatching { dial.connect("pc", 22, 8_000) }.exceptionOrNull()
    check(error is GhostexException && error.errorCode == GhostexErrorCode.CANCELLED) { "ended with $error" }
    took(computers.ms(), 1_200L..1_400L)
    check(computers.open.isEmpty()) { "${computers.open.size} tries are left open" }
  }
  case("three dials at once have eight tries open at one computer") {
    val computers = Computers { _, _ -> Lost }
    val dials = (1..3).map { thread { runCatching { computers.dial(pc).connect("pc", 22, 3_000) } } }
    dials.forEach { it.join() }
    check(computers.mostOpen == 8) { "${computers.mostOpen} were open at once" }
    check(computers.open.isEmpty()) { "${computers.open.size} tries are left open" }
  }
  case("a first try takes the place of the oldest silent repeat, never of one that has just connected") {
    val computers = Computers { _, at -> if (at in 400L..550L || at >= 2_280) Answers(20) else Lost }
    val connected = computers.dial(pc).connect("pc", 22, 3_000)
    took(computers.ms(), 500L..590L)
    computers.until(600)
    val first = thread { runCatching { computers.dial(pc).connect("pc", 22, 1_800) } }
    computers.until(700)
    val second = thread { runCatching { computers.dial(pc).connect("pc", 22, 1_700) } }
    computers.until(2_300)
    val before = computers.open.toList()
    check(before.size == 8 && before.first() === connected) { "${before.size} are open, the connected one at ${before.indexOf(connected)}" }
    computers.dial(pc).connect("pc", 22, 3_000)
    took(computers.ms(), 2_310L..2_390L)
    // The connected one, the first tries of the two dials, and then their repeats.
    val gone = before.indices.filter { before[it] !in computers.open }
    check(gone == listOf(3)) { "ended were $gone" }
    listOf(first, second).forEach { it.join() }
    check(computers.mostOpen == 8) { "${computers.mostOpen} were open at once" }
  }
  case("with eight connections in their sign-in a first try waits until one of them is over") {
    val computers = Computers { _, _ -> Answers(10) }
    val signingIn = (1..8).map { computers.dial(pc).also { dial -> dial.connect("pc", 22, 1_000) } }
    val ninth = thread { runCatching { computers.dial(pc).connect("pc", 22, 3_000) } }
    Thread.sleep(700)
    check(computers.tries.size == 8) { "${computers.tries.size} tries went out" }
    signingIn[4].leave()
    ninth.join(400)
    check(!ninth.isAlive && computers.tries.size == 9) { "${computers.tries.size} tries went out" }
  }
  case("a first try that finds no place ends with its dial's time") {
    val computers = Computers { _, _ -> Answers(10) }
    repeat(8) { computers.dial(pc).connect("pc", 22, 1_000) }
    val from = computers.ms()
    val error = runCatching { computers.dial(pc).connect("pc", 22, 800) }.exceptionOrNull()
    check(error is SocketTimeoutException) { "ended with $error" }
    took(computers.ms() - from, 790L..1_000L)
  }
  case("another address has places of its own") {
    val computers = Computers { _, _ -> Lost }
    val dials = listOf(pc, other, pc, other).map { at -> thread { runCatching { computers.dial(at).connect("pc", 22, 2_200) } } }
    dials.forEach { it.join() }
    check(computers.mostOpen == 16) { "${computers.mostOpen} were open at once" }
  }
  case("without askAgainMs a silent computer is asked twice, as before") {
    val computers = Computers { _, _ -> Lost }
    val error = runCatching { computers.dial(pc, askAgainMs = 0).connect("pc", 22, 2_000) }.exceptionOrNull()
    check(error is SocketTimeoutException) { "ended with $error" }
    took(computers.ms(), 2_000L..2_300L)
    check(computers.tries.size == 2) { "${computers.tries.size} tries" }
  }
}

/** These checks alone: they need no network, no sshd and no other part of the app. */
internal object TcpDialChecks {
  @JvmStatic
  fun main(args: Array<String>) {
    var failed = 0
    tcpDialChecks { name, work ->
      val error = runCatching(work).exceptionOrNull()
      if (error != null) failed++
      println(if (error == null) "ok      $name" else "FAILED  $name: $error")
    }
    println("$failed failed")
    if (failed > 0) kotlin.system.exitProcess(1)
  }
}
