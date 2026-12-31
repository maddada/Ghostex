package expo.modules.ghostexnative

import java.net.ConnectException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketAddress
import java.net.SocketException
import java.net.SocketTimeoutException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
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
  /** When each try left, in ms since the dial began. */
  val times = CopyOnWriteArrayList<Long>()
  val open = CopyOnWriteArrayList<Socket>()
  @Volatile var mostOpen = 0
  private val from = System.nanoTime()

  fun ms() = (System.nanoTime() - from) / 1_000_000

  inner class Try : Socket() {
    private val closed = CountDownLatch(1)

    override fun connect(endpoint: SocketAddress, timeout: Int) {
      val address = (endpoint as InetSocketAddress).address
      tries.add(address)
      times.add(ms())
      synchronized(open) {
        open.add(this)
        mostOpen = maxOf(mostOpen, open.size)
      }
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

  private val counted = ConcurrentHashMap<InetAddress, GhostexTries>()
  fun triesAt(address: InetAddress) = counted.getOrPut(address) { GhostexTries() }

  fun dial(vararg addresses: InetAddress, askAgainMs: Long = 500) =
    GhostexTcpDial({ Try() }, { addresses.toList() }, askAgainMs) { address, _ -> triesAt(address) }
}

private val pc = InetAddress.getByName("100.64.0.1")
private val other = InetAddress.getByName("100.64.0.2")

private fun took(ms: Long, wanted: LongRange) = check(ms in wanted) { "took $ms ms, wanted $wanted" }

internal fun tcpDialChecks(case: (String, () -> Unit) -> Unit) {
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
  case("at a gap of 250 ms a try stays open long enough for an answer that takes 1.2 s") {
    val computers = Computers { _, at -> if (at < 900) Lost else Answers(1_200) }
    computers.dial(pc, askAgainMs = 250).connect("pc", 22, 8_000)
    took(computers.ms(), 2_200L..2_450L)
    check(computers.open.size == 1) { "${computers.open.size} tries are left open" }
  }
  case("at a gap of 250 ms a silent computer is asked quickly for 2 s, then every 500 ms, 12 times in all") {
    val computers = Computers { _, _ -> Lost }
    runCatching { computers.dial(pc, askAgainMs = 250).connect("pc", 22, 5_500) }
    check(computers.times.size == 12) { "asked at ${computers.times}" }
    val gaps = computers.times.zipWithNext { one, next -> next - one }
    check(gaps.take(8).all { it in 200L..400L } && gaps.drop(8).all { it in 450L..650L }) { "gaps of $gaps ms" }
    check(computers.mostOpen == 7) { "${computers.mostOpen} were open at once" }
    check(computers.open.isEmpty()) { "${computers.open.size} tries are left open" }
  }
  case("three dials at once ask a silent computer no more often than one, with at most eight tries open") {
    val computers = Computers { _, _ -> Lost }
    List(3) { thread { runCatching { computers.dial(pc, askAgainMs = 250).connect("pc", 22, 5_500) } } }.forEach { it.join() }
    check(computers.tries.size == 12) { "${computers.tries.size} tries" }
    check(computers.mostOpen <= 8) { "${computers.mostOpen} were open at once" }
    check(computers.open.isEmpty()) { "${computers.open.size} tries are left open" }
  }
  case("a dial right after others that heard nothing asks once, and connects when that is answered") {
    val computers = Computers { _, at -> if (at < 4_000) Lost else Answers(700) }
    runCatching { computers.dial(pc, askAgainMs = 250).connect("pc", 22, 4_100) }
    computers.dial(pc, askAgainMs = 250).connect("pc", 22, 8_000)
    took(computers.ms(), 4_800L..5_000L)
    check(computers.tries.size == 13) { "${computers.tries.size} tries" }
  }
  case("a computer that closed two connections before the sign-in is asked every 500 ms from the start") {
    val computers = Computers { _, _ -> Lost }
    repeat(2) { computers.triesAt(pc).closedEarly() }
    runCatching { computers.dial(pc, askAgainMs = 250).connect("pc", 22, 2_200) }
    check(computers.tries.size == 5) { "asked at ${computers.times}" }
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
    val failed = AtomicInteger()
    val running = ArrayList<Thread>()
    // Side by side: they mostly wait.
    tcpDialChecks { name, work ->
      running += thread {
        val error = runCatching(work).exceptionOrNull()
        if (error != null) failed.incrementAndGet()
        println(if (error == null) "ok      $name" else "FAILED  $name: $error")
      }
    }
    running.forEach { it.join() }
    println("$failed failed")
    if (failed.get() > 0) kotlin.system.exitProcess(1)
  }
}
