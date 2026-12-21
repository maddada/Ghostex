// The `ghostex` module and the CommonJS loader of a script extension, evaluated first in its
// QuickJS engine (engine.rs). The engine calls `__ghostexHost.*`; the `__gx_*` natives are the only
// way out, and gxserver checks every permission on its side, never here.
(function (global) {
  "use strict";
  var native = {
    log: global.__gx_log,
    read: global.__gx_read,
    done: global.__gx_done,
    request: global.__gx_request,
    post: global.__gx_post,
    storageGet: global.__gx_storage_get,
    storageSet: global.__gx_storage_set,
  };
  [
    "__gx_log",
    "__gx_read",
    "__gx_done",
    "__gx_request",
    "__gx_post",
    "__gx_storage_get",
    "__gx_storage_set",
  ].forEach(function (name) {
    delete global[name];
  });

  function describe(error) {
    if (error instanceof Error) return error.message || String(error);
    if (typeof error === "string") return error;
    try {
      return JSON.stringify(error);
    } catch (_) {
      return String(error);
    }
  }

  function format(args) {
    return Array.prototype.map
      .call(args, function (value) {
        if (typeof value === "string") return value;
        if (value instanceof Error) return value.stack ? value.message + "\n" + value.stack : String(value);
        try {
          var text = JSON.stringify(value);
          return text === undefined ? String(value) : text;
        } catch (_) {
          return String(value);
        }
      })
      .join(" ");
  }

  function logger(level) {
    return function () {
      native.log(level, format(arguments));
    };
  }
  global.console = Object.freeze({
    log: logger("log"),
    info: logger("info"),
    debug: logger("debug"),
    warn: logger("warn"),
    error: logger("error"),
  });

  // ---- requests answered by gxserver (ai.quick, session) ----
  var nextRequest = 1;
  var waiting = {};
  function request(kind, payload) {
    var id = nextRequest++;
    return new Promise(function (resolve, reject) {
      waiting[id] = { resolve: resolve, reject: reject };
      native.request(id, kind, JSON.stringify(payload));
    });
  }

  // ---- the extension's own handlers ----
  var declared = { actions: {}, slots: {} };
  var actions = {};
  var slots = {};
  var listeners = { "reply.done": [], "message.sent": [] };

  function effectsOf(event) {
    var list = event && event.__effects;
    if (!list) throw new Error("Pass the event your handler got, for example ctx.composer.replace(event, text).");
    return list;
  }

  function sessionRefOf(value) {
    if (typeof value === "string") return value;
    if (value && typeof value.session === "string") return value.session;
    return null;
  }

  var ctx = Object.freeze({
    addAction: function (handler) {
      if (!handler || typeof handler.run !== "function") throw new TypeError("addAction needs { id, run }.");
      if (!declared.actions[handler.id])
        throw new Error('Action "' + handler.id + '" isn\'t in contributes.actions of ghostex-extension.json.');
      actions[handler.id] = handler.run;
    },
    addSlot: function (handler) {
      if (!handler || typeof handler.render !== "function") throw new TypeError("addSlot needs { id, render }.");
      if (!declared.slots[handler.id])
        throw new Error('Slot "' + handler.id + '" isn\'t in contributes.slots of ghostex-extension.json.');
      slots[handler.id] = handler;
    },
    composer: Object.freeze({
      replace: function (event, text) {
        effectsOf(event).push({ type: "replaceDraft", text: String(text), revision: event.draft.revision });
      },
      insert: function (event, text) {
        effectsOf(event).push({ type: "insertDraft", text: String(text) });
      },
    }),
    toast: function (event, options) {
      var value = typeof options === "string" ? { text: options } : options || {};
      effectsOf(event).push({ type: "toast", text: String(value.text || ""), undo: value.undo === true });
    },
    ai: Object.freeze({
      quick: function (prompt) {
        return request("ai.quick", { prompt: String(prompt) });
      },
    }),
    session: function (session) {
      return request("session", { session: sessionRefOf(session) });
    },
    on: function (name, handler) {
      if (!listeners[name]) throw new Error('Unknown event "' + name + '": use "reply.done" or "message.sent".');
      if (typeof handler !== "function") throw new TypeError("on needs a function.");
      listeners[name].push(handler);
    },
    slots: Object.freeze({
      refresh: function (session) {
        native.post(JSON.stringify({ type: "refresh", session: session == null ? null : sessionRefOf(session) }));
      },
    }),
    storage: Object.freeze({
      get: function (key) {
        var answer = JSON.parse(native.storageGet(String(key)));
        if (answer.error) return Promise.reject(new Error(answer.error));
        return Promise.resolve(answer.value === null ? undefined : answer.value);
      },
      set: function (key, value) {
        var error = native.storageSet(String(key), JSON.stringify(value === undefined ? null : value));
        return error ? Promise.reject(new Error(error)) : Promise.resolve();
      },
    }),
  });

  var ghostex = Object.freeze({
    defineExtension: function (setup) {
      if (typeof setup !== "function") throw new TypeError("defineExtension needs a function (ctx) => { … }.");
      return Object.freeze({ __ghostexSetup: setup });
    },
  });

  // ---- CommonJS inside the extension's folder ----
  var modules = {};
  function makeRequire(dir) {
    return function require(name) {
      if (name === "ghostex") return ghostex;
      var found = JSON.parse(native.read(dir, String(name)));
      if (found.error) throw new Error(found.error);
      if (modules[found.path]) return modules[found.path].exports;
      var module = { exports: {} };
      modules[found.path] = module;
      if (found.json) {
        module.exports = JSON.parse(found.source);
        return module.exports;
      }
      var body = new Function("exports", "require", "module", "__filename", "__dirname", found.source);
      body.call(module.exports, module.exports, makeRequire(found.dir), module, found.path, found.dir);
      return module.exports;
    };
  }

  function settle(callId, effects, result) {
    Promise.resolve(result).then(
      function () {
        native.done(callId, JSON.stringify({ ok: true, effects: effects }));
      },
      function (error) {
        native.done(callId, JSON.stringify({ ok: false, effects: effects, message: describe(error) }));
      }
    );
  }

  function renderAnswer(value) {
    if (value === null || value === undefined) return { result: null };
    if (typeof value !== "object") return { error: "render must return { html, height? } or null." };
    return { result: { html: String(value.html == null ? "" : value.html), height: value.height } };
  }

  var host = Object.freeze({
    load: function (main, contributes) {
      var parsed = JSON.parse(contributes);
      parsed.actions.forEach(function (id) {
        declared.actions[id] = true;
      });
      parsed.slots.forEach(function (id) {
        declared.slots[id] = true;
      });
      var exported = makeRequire("")("./" + main);
      var definition = exported && (exported.__ghostexSetup ? exported : exported.default);
      var setup =
        definition && definition.__ghostexSetup
          ? definition.__ghostexSetup
          : typeof exported === "function"
            ? exported
            : null;
      if (!setup) return "The main file must export defineExtension(...): module.exports = gx.defineExtension((ctx) => { … }).";
      var result = setup(ctx);
      if (result && typeof result.then === "function") {
        result.then(null, function (error) {
          console.error("Setup failed: " + describe(error));
        });
      }
      return "";
    },
    invoke: function (callId, kind, id, eventJson, dataJson) {
      var event = JSON.parse(eventJson);
      var effects = [];
      Object.defineProperty(event, "__effects", { value: effects });
      var run = kind === "action" ? actions[id] : slots[id] && slots[id].onMessage;
      if (!run) {
        native.done(
          callId,
          JSON.stringify({
            ok: false,
            effects: [],
            message: kind === "action" ? 'Nothing handles action "' + id + '".' : 'Slot "' + id + '" takes no messages.',
          })
        );
        return "";
      }
      var result;
      try {
        result = kind === "action" ? run(event) : run(event, JSON.parse(dataJson));
      } catch (error) {
        native.done(callId, JSON.stringify({ ok: false, effects: effects, message: describe(error) }));
        return "";
      }
      settle(callId, effects, result);
      return "";
    },
    render: function (slotId, session, seq) {
      var slot = slots[slotId];
      if (!slot) return JSON.stringify({ result: null });
      var value;
      try {
        value = slot.render(session);
      } catch (error) {
        return JSON.stringify({ error: describe(error) });
      }
      if (value && typeof value.then === "function") {
        value.then(
          function (resolved) {
            var answer = renderAnswer(resolved);
            answer.type = "rendered";
            answer.slot = slotId;
            answer.session = session;
            answer.seq = seq;
            native.post(JSON.stringify(answer));
          },
          function (error) {
            native.post(JSON.stringify({ type: "rendered", slot: slotId, session: session, seq: seq, error: describe(error) }));
          }
        );
        return JSON.stringify({ pending: true });
      }
      return JSON.stringify(renderAnswer(value));
    },
    emit: function (name, payloadJson) {
      var payload = JSON.parse(payloadJson);
      (listeners[name] || []).forEach(function (handler) {
        try {
          var result = handler(payload);
          if (result && typeof result.then === "function") {
            result.then(null, function (error) {
              console.error(name + " handler failed: " + describe(error));
            });
          }
        } catch (error) {
          console.error(name + " handler failed: " + describe(error));
        }
      });
      return "";
    },
    resolve: function (id, ok, json) {
      var entry = waiting[id];
      if (!entry) return "";
      delete waiting[id];
      if (ok) entry.resolve(JSON.parse(json));
      else entry.reject(new Error(json));
      return "";
    },
  });
  Object.defineProperty(global, "__ghostexHost", { value: host, writable: false, configurable: false });
})(globalThis);
