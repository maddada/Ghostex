package android.os;

/** `uptimeMillis` stands still while the phone sleeps, `elapsedRealtime` doesn't; the lab says how long it slept. */
public final class SystemClock {
  private static final java.util.concurrent.atomic.AtomicLong slept = new java.util.concurrent.atomic.AtomicLong();
  public static void labSlept(long ms) { slept.addAndGet(ms); }
  public static long uptimeMillis() { return System.nanoTime() / 1_000_000; }
  public static long elapsedRealtime() { return uptimeMillis() + slept.get(); }
  public static long elapsedRealtimeNanos() { return elapsedRealtime() * 1_000_000; }
  public static void sleep(long ms) {
    try { Thread.sleep(ms); } catch (InterruptedException ignored) { Thread.currentThread().interrupt(); }
  }
  public static long currentThreadTimeMillis() { return java.lang.management.ManagementFactory.getThreadMXBean().getCurrentThreadCpuTime() / 1_000_000; }
}
