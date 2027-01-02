package android.net;

import java.io.IOException;
import java.net.*;

/** One network of the lab's phone: a name and the address its interface has. */
public class Network {
  private final String name, address, transport;

  public Network(String name, String address, String transport) {
    this.name = name;
    this.address = address;
    this.transport = transport;
  }

  public String labTransport() { return transport; }
  LinkProperties labLinkProperties() { return new LinkProperties(name, address); }
  public long getNetworkHandle() { return name.hashCode() & 0xffffffffL; }

  public void bindSocket(Socket socket) throws IOException { socket.bind(new InetSocketAddress(address, 0)); }
  public void bindSocket(DatagramSocket socket) throws IOException { socket.bind(new InetSocketAddress(address, 0)); }
  public InetAddress[] getAllByName(String host) throws UnknownHostException { return InetAddress.getAllByName(host); }
  public InetAddress getByName(String host) throws UnknownHostException { return InetAddress.getByName(host); }

  @Override public boolean equals(Object other) { return other instanceof Network && ((Network) other).name.equals(name); }
  @Override public int hashCode() { return name.hashCode(); }
  @Override public String toString() { return name; }
}
