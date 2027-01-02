package android.net;

public final class NetworkCapabilities {
  public static final int NET_CAPABILITY_INTERNET = 12, NET_CAPABILITY_NOT_VPN = 15, NET_CAPABILITY_VALIDATED = 16,
    NET_CAPABILITY_NOT_METERED = 11, NET_CAPABILITY_NOT_SUSPENDED = 21, NET_CAPABILITY_NOT_ROAMING = 18, NET_CAPABILITY_FOREGROUND = 19;
  public static final int TRANSPORT_CELLULAR = 0, TRANSPORT_WIFI = 1, TRANSPORT_BLUETOOTH = 2, TRANSPORT_ETHERNET = 3, TRANSPORT_VPN = 4;
  private final String transport;

  NetworkCapabilities(String transport) { this.transport = transport; }

  public boolean hasTransport(int type) {
    return type == (transport.equals("wifi") ? TRANSPORT_WIFI : transport.equals("vpn") ? TRANSPORT_VPN : TRANSPORT_CELLULAR);
  }

  public boolean hasCapability(int capability) {
    if (capability == NET_CAPABILITY_NOT_VPN) return !transport.equals("vpn");
    if (capability == NET_CAPABILITY_NOT_METERED) return !transport.equals("cellular");
    return true;
  }
}
