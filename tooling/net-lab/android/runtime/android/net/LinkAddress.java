package android.net;

import java.net.InetAddress;

/** One address a network gave the phone. */
public class LinkAddress {
  private final InetAddress address;

  LinkAddress(InetAddress address) { this.address = address; }

  public InetAddress getAddress() { return address; }
  public int getPrefixLength() { return 24; }
  @Override public String toString() { return address.getHostAddress() + "/24"; }
}
