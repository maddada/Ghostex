package android.net;

import java.util.*;

public class NetworkRequest {
  final Set<Integer> capabilities, transports;

  private NetworkRequest(Set<Integer> capabilities, Set<Integer> transports) {
    this.capabilities = capabilities;
    this.transports = transports;
  }

  boolean matches(Network network) {
    NetworkCapabilities own = new NetworkCapabilities(network.labTransport());
    for (int capability : capabilities) if (!own.hasCapability(capability)) return false;
    if (transports.isEmpty()) return true;
    for (int transport : transports) if (own.hasTransport(transport)) return true;
    return false;
  }

  public static class Builder {
    private final Set<Integer> capabilities = new HashSet<>(Arrays.asList(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)), transports = new HashSet<>();
    public Builder addCapability(int capability) { capabilities.add(capability); return this; }
    public Builder removeCapability(int capability) { capabilities.remove(capability); return this; }
    public Builder clearCapabilities() { capabilities.clear(); return this; }
    public Builder addTransportType(int transport) { transports.add(transport); return this; }
    public Builder removeTransportType(int transport) { transports.remove(transport); return this; }
    public NetworkRequest build() { return new NetworkRequest(new HashSet<>(capabilities), new HashSet<>(transports)); }
  }
}
