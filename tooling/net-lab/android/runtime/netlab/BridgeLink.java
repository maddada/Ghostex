package netlab;

import java.io.*;
import java.lang.reflect.*;
import java.net.*;
import java.nio.channels.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.*;
import java.util.concurrent.atomic.AtomicInteger;
import org.json.*;

/** Java's end of the socket to the Go bridge (tooling/net-lab/bridge/host), in place of gomobile's JNI. */
public final class BridgeLink {
  private static final Map<Integer, CompletableFuture<JSONObject>> WAITING = new ConcurrentHashMap<>();
  private static final Map<Integer, Object> CALLBACKS = new ConcurrentHashMap<>();
  private static final AtomicInteger NEXT = new AtomicInteger(1);
  private static final ExecutorService WORK = Executors.newCachedThreadPool(work -> {
    Thread thread = new Thread(work, "bridge-callback");
    thread.setDaemon(true);
    return thread;
  });
  private static OutputStream out;

  public static void connect(String socket) throws IOException {
    SocketChannel channel = SocketChannel.open(UnixDomainSocketAddress.of(socket));
    // A channel's own streams share one lock, so a blocked read would hold every write back.
    out = new OutputStream() {
      @Override public void write(int one) throws IOException { write(new byte[] {(byte) one}); }
      @Override public void write(byte[] bytes, int from, int count) throws IOException {
        java.nio.ByteBuffer buffer = java.nio.ByteBuffer.wrap(bytes, from, count);
        while (buffer.hasRemaining()) channel.write(buffer);
      }
    };
    InputStream in = new InputStream() {
      @Override public int read() throws IOException { byte[] one = new byte[1]; return read(one, 0, 1) < 0 ? -1 : one[0] & 0xff; }
      @Override public int read(byte[] bytes, int from, int count) throws IOException { return channel.read(java.nio.ByteBuffer.wrap(bytes, from, count)); }
    };
    BufferedReader lines = new BufferedReader(new InputStreamReader(in, StandardCharsets.UTF_8));
    Thread reader = new Thread(() -> read(lines), "bridge-link");
    reader.setDaemon(true);
    reader.start();
  }

  private static void read(BufferedReader lines) {
    try {
      for (String text; (text = lines.readLine()) != null; ) {
        JSONObject line = new JSONObject(text);
        if (line.has("call")) WORK.execute(() -> answer(line));
        else {
          CompletableFuture<JSONObject> waiting = WAITING.remove(line.getInt("id"));
          if (waiting != null) waiting.complete(line);
        }
      }
    } catch (IOException | JSONException error) {
      error.printStackTrace();
    }
    for (CompletableFuture<JSONObject> waiting : WAITING.values()) waiting.completeExceptionally(new IOException("The bridge ended."));
  }

  private static void send(JSONObject line) throws IOException {
    synchronized (WAITING) { out.write((line + "\n").getBytes(StandardCharsets.UTF_8)); }
  }

  public static Object call(String name, Object[] args) throws Exception { return callOn(0, name, args); }

  /** Asks something the bridge handed out before, such as a Dial, by its number there; 0 is the bridge itself. */
  public static Object callOn(int target, String name, Object[] args) throws Exception {
    JSONArray values = new JSONArray();
    for (Object arg : args) {
      if (arg == null || arg instanceof String || arg instanceof Number || arg instanceof Boolean) values.put(arg == null ? JSONObject.NULL : arg);
      else if (arg instanceof byte[]) values.put(Base64.getEncoder().encodeToString((byte[]) arg));
      else {
        int object = NEXT.getAndIncrement();
        CALLBACKS.put(object, arg);
        values.put(object);
      }
    }
    int id = NEXT.getAndIncrement();
    CompletableFuture<JSONObject> answer = new CompletableFuture<>();
    WAITING.put(id, answer);
    JSONObject question = new JSONObject().put("id", id).put("call", name).put("args", values);
    if (target != 0) question.put("object", target);
    send(question);
    JSONObject line = answer.get();
    if (line.has("error")) throw new Exception(line.getString("error"));
    Object value = line.opt("ok");
    return value == JSONObject.NULL ? null : value;
  }

  private static void answer(JSONObject line) {
    JSONObject reply = new JSONObject();
    try {
      reply.put("id", line.getInt("id"));
      Object target = CALLBACKS.get(line.getInt("object"));
      JSONArray args = line.optJSONArray("args");
      Object value = null;
      for (Class<?> type : target.getClass().getInterfaces()) for (Method method : type.getMethods()) {
        if (!method.getName().equals(line.getString("call"))) continue;
        Class<?>[] kinds = method.getParameterTypes();
        Object[] values = new Object[kinds.length];
        for (int i = 0; i < kinds.length; i++) {
          Object arg = args.get(i);
          values[i] = kinds[i] == long.class ? (Object) ((Number) arg).longValue() : kinds[i] == int.class ? (Object) ((Number) arg).intValue()
            : kinds[i] == double.class ? (Object) ((Number) arg).doubleValue() : arg == JSONObject.NULL ? null : arg;
        }
        method.setAccessible(true);
        value = method.invoke(target, values);
      }
      reply.put("ok", value == null ? JSONObject.NULL : value);
    } catch (InvocationTargetException error) {
      reply.put("error", String.valueOf(error.getCause()));
    } catch (Exception error) {
      reply.put("error", String.valueOf(error));
    }
    try { send(reply); } catch (IOException ignored) { }
  }
}
