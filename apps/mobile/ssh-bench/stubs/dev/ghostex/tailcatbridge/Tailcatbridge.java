package dev.ghostex.tailcatbridge;

public class Tailcatbridge {
  public static Dial newDial(String id) { return new Dial(); }
  public static long startForward(String id, String address, long port) { throw new IllegalStateException("no tunnel in the bench"); }
  public static String lastError(String id) { return ""; }
}
