package dev.ghostex.tailcatbridge;

/** The bench dials plain SSH; the tunnel has its own tests (apps/mobile/tailcat-bridge). */
public class Dial {
  public void addAddress(String address) {}
  public void setStagger(long ms) {}
  public long start(long port) { throw new IllegalStateException("no tunnel in the bench"); }
  public void cancel() {}
  public long address() { return 0; }
  public boolean reused() { return false; }
}
