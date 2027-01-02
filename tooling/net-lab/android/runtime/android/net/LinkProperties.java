package android.net;

import java.net.InetAddress;
import java.net.UnknownHostException;
import java.util.List;

/** The addresses of one network; Android tells them just after the network itself. */
public final class LinkProperties {
  private final String device;
  private final List<LinkAddress> addresses;

  LinkProperties(String device, String address) {
    this.device = device;
    try {
      addresses = List.of(new LinkAddress(InetAddress.getByName(address)));
    } catch (UnknownHostException error) {
      throw new IllegalArgumentException(address, error);
    }
  }

  public String getInterfaceName() { return device; }
  public List<LinkAddress> getLinkAddresses() { return addresses; }
}
