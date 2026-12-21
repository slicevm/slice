// Slice (Nexus-JS) Ultra-Core Bootstrap Prelude (`00_ultra_core.js`)
// Evaluated eagerly on realm creation; registers self-replacing lazy getters (`__defLazy`)
// for Shards 1..=7 so unused WinterTC/Node.js subsystems incur 0 bytes of parse/eval cost.
(function() {
  // Capture eager native host bridges into lexical closures once at warm realm init (#246)
  // so prelude hot paths never perform mutable global lookups. Lazily registered host bridges
  // (`__slice_kv_*`, `__slice_http_*`, `__slice_eval_sandbox`, etc.) are registered with
  // `Attribute::empty()` (non-writable, non-enumerable, non-configurable).
  var __hostConsoleLog = __slice_console_log;
  var __hostChargeMem = __slice_charge_mem;
  var __hostEnvGet = __slice_env_get;
  var __hostEnvJson = __slice_env_json;
  var __hostExtCall = __slice_ext_call;
  var __hostMarkWaitUntil = __slice_mark_wait_until;
  var __hostProcessCtl = __slice_process_ctl;
  var __hostTimerSet = __slice_timer_set;
  var __hostTimerCtl = __slice_timer_ctl;
  var __hostImmediateSet = __slice_immediate_set;
  var __hostMapErrorStack = __slice_map_error_stack;
  var __hostLoadBuiltin = __slice_load_builtin;
  var __hostCasRequire = typeof __slice_cas_require === "function" ? __slice_cas_require : null;
  var __hostLazyPrelude = __slice_lazy_prelude;
  var __hostHttpIsActive = __slice_http_is_active;

  var __sliceLazyImpls = Object.create(null);
  function __regLazy(name, fn) {
    if (typeof name === "string" && typeof fn === "function" && !(name in __sliceLazyImpls)) {
      __sliceLazyImpls[name] = fn;
    }
  }

  globalThis.__export = function(t, a) {
    for (var k in a) Object.defineProperty(t, k, { get: a[k], enumerable: true });
  };
  globalThis.__toCommonJS = function(m) {
    return m;
  };
  function __toEsm(mod) {
    if (mod && mod.__esModule) return mod;
    var ns = {};
    Object.defineProperty(ns, "__esModule", { value: true });
    if (mod != null && (typeof mod === "object" || typeof mod === "function")) {
      var keys = Object.keys(mod);
      for (var i = 0; i < keys.length; i++) {
        var k = keys[i];
        if (k !== "default" && k !== "__esModule") {
          Object.defineProperty(ns, k, {
            enumerable: true,
            configurable: true,
            get: (function(key) { return function() { return mod[key]; }; })(k)
          });
        }
      }
    }
    ns.default = mod;
    return ns;
  }
  function __exportStar(to, from) {
    if (from != null && (typeof from === "object" || typeof from === "function")) {
      var keys = Object.keys(from);
      for (var i = 0; i < keys.length; i++) {
        var k = keys[i];
        if (k !== "default" && k !== "__esModule" && !Object.prototype.hasOwnProperty.call(to, k)) {
          Object.defineProperty(to, k, {
            value: from[k],
            writable: true,
            enumerable: true,
            configurable: true
          });
        }
      }
    }
    return to;
  }
  globalThis.__shMask = 0;
  globalThis.__shardProps = {};
  var __lazyInited = false;
  var __wu = [];
  function __markLazyInited() { __lazyInited = true; }
  function __loadShard(id) {
    if (!__lazyInited) {
      if (
        (id === 1 && globalThis.URL) ||
        (id === 2 && globalThis.TextEncoder) ||
        (id === 3 && globalThis.ReadableStream) ||
        (id === 4 && globalThis.crypto) ||
        (id === 5 && globalThis.Buffer) ||
        (id === 7 && globalThis.WebSocket) ||
        (id === 8 && globalThis.Worker) ||
        (id === 9 && globalThis.WebAssembly) ||
        (id === 10 && globalThis.fetch) ||
        (id === 11 && globalThis.Request) ||
        (id === 12 && globalThis.URLPattern) ||
        (id === 13 && globalThis.EventTarget) ||
        (id === 14 && globalThis.TransformStream) ||
        (id === 15 && globalThis.FormData) ||
        (id === 16 && globalThis.structuredClone) ||
        (id === 17 && globalThis.Buffer && globalThis.Buffer.prototype._hasBinRW) ||
        (id === 18 && globalThis.Intl) ||
        (id === 29 && globalThis.navigator)
      ) {
        globalThis.__shMask |= (1 << id);
        return;
      }
    }
    if ((id === 7 || id === 8) && (globalThis.__shMask & (1 << 13)) === 0 && (__lazyInited || !globalThis.EventTarget)) {
      __loadShard(13);
    }
    if (id === 8 && (globalThis.__shMask & 4) === 0 && (__lazyInited || !globalThis.TextEncoder)) {
      __loadShard(2);
    }
    if (id === 10 && (globalThis.__shMask & (1 << 11)) === 0 && (__lazyInited || !globalThis.Request)) {
      __loadShard(11);
    }
    if (id === 14 && (globalThis.__shMask & 8) === 0 && (__lazyInited || !globalThis.ReadableStream)) {
      __loadShard(3);
    }
    if (id === 17 && (globalThis.__shMask & 32) === 0 && (__lazyInited || !globalThis.Buffer)) {
      __loadShard(5);
    }
    var bit = 1 << id;
    if ((globalThis.__shMask & bit) === 0) {
      globalThis.__shMask |= bit;
      var ns = globalThis.__shardProps[id];
      if (ns) {
        for (var i = 0; i < ns.length; i++) {
          Object.defineProperty(globalThis, ns[i], {
            value: undefined,
            writable: true,
            enumerable: false,
            configurable: true
          });
        }
      }
      __hostLazyPrelude(id);
    }
  }
  Object.defineProperty(globalThis, "__slice_ensure_shard", {
    value: __loadShard,
    writable: false,
    enumerable: false,
    configurable: false
  });

  function __dispatchFetch(h) {
    if (!__hostHttpIsActive()) return;
    if (!__sliceLazyImpls.dispatch_fetch) __loadShard(11);
    return __sliceLazyImpls.dispatch_fetch(h);
  }

  function __fastConsoleLog(a) {
    if (arguments.length === 1 && (typeof a !== "object" || a === null)) {
      __hostConsoleLog(a);
      return;
    }
    __loadShard(6);
    return globalThis.console.log.apply(globalThis.console, arguments);
  }

  globalThis.console = {
    log: __fastConsoleLog,
    info: __fastConsoleLog,
    warn: __fastConsoleLog,
    error: __fastConsoleLog,
    debug: __fastConsoleLog
  };

  globalThis.print = __hostConsoleLog;
  globalThis.env = function(k) {
    if (typeof k !== "string" || k.length === 0) {
      throw new TypeError("env(key): key must be a non-empty string");
    }
    return __hostEnvGet(k);
  };
  globalThis.WinterTC = {
    route: function(method, url) {
      return JSON.stringify({
        status: 200,
        runtime: "Slice-NexusJS",
        wintertc: true,
        method: String(method),
        url: String(url)
      });
    }
  };

  var __pExitCode = undefined;
  var __argvCache = null;
  function __pLazy(m) {
    return function() {
      __slice_process_ctl(0);
      __loadShard(29);
      return globalThis.process[m].apply(globalThis.process, arguments);
    };
  }

  var __ProcProto = {
    on: __pLazy("on"),
    once: __pLazy("once"),
    off: __pLazy("off"),
    addListener: __pLazy("addListener"),
    removeListener: __pLazy("removeListener"),
    removeAllListeners: __pLazy("removeAllListeners"),
    listeners: __pLazy("listeners"),
    listenerCount: __pLazy("listenerCount"),
    emitWarning: __pLazy("emitWarning")
  };

  var __proc = Object.create(__ProcProto);
  __proc.pid = 1;
  __proc.env = { NODE_ENV: "production" };
  __proc.cwd = function() { return __slice_process_ctl(3); };
  __proc._exited = false;
  __proc._resetExitCode = function() {
    __pExitCode = undefined;
    __argvCache = null;
    __proc._exited = false;
  };
  __proc.version = "v24.0.0";
  __proc.versions = { node: "24.0.0" };
  __proc.exit = function(code) {
    __ntQ.length = 0;
    __qmQ.length = 0;
    __mtS = false;
    __slice_process_ctl(2, code);
  };
  Object.defineProperties(__proc, {
    platform: { get: __slice_os_platform, enumerable: true, configurable: true },
    arch: { get: __slice_os_arch, enumerable: true, configurable: true },
    exitCode: {
      get: function() { return __pExitCode; },
      set: function(v) {
        __pExitCode = v;
        if (v !== undefined) __slice_process_ctl(0);
      },
      enumerable: true,
      configurable: true
    },
    argv: {
      get: function() {
        if (!__argvCache) __argvCache = __slice_process_ctl(1);
        return __argvCache;
      },
      set: function(v) {
        __slice_process_ctl(0);
        __argvCache = v;
      },
      enumerable: true,
      configurable: true
    }
  });
  globalThis.process = __proc;

  function __syncProcessEnv(load) {
    if (!load) {
      globalThis.process.env = { NODE_ENV: "production" };
      return;
    }
    var m = JSON.parse(__slice_env_json());
    m.NODE_ENV = m.NODE_ENV || "production";
    globalThis.process.env = m;
  }

  var __orand = Math.random;
  var __onow = Date.now;
  var __perfNowNative = __slice_perf_now;
  var __detRand = function() {
    var v = __slice_det_random();
    return v >= 0 ? v : __orand();
  };
  var __detNow = function() {
    var v = __slice_det_now();
    return v >= 0 ? v : __onow();
  };
  var __detPerfNow = function() {
    var v = __slice_det_now();
    return (v >= 0 ? v : __onow()) - 1700000000000;
  };
  globalThis.performance = {
    now: __perfNowNative
  };
  function __setDetMode(on) {
    if (on) {
      Math.random = __detRand;
      Date.now = __detNow;
      globalThis.performance.now = __detPerfNow;
    } else {
      if (Math.random === __detRand) Math.random = __orand;
      if (Date.now === __detNow) Date.now = __onow;
      globalThis.performance.now = __perfNowNative;
    }
  }

  // `process.nextTick` & `queueMicrotask`:
  // Speculative On-Demand `Promise.prototype.then` Hook:
  // By default, `Promise.prototype.then` stays bound to Boa's native Rust `__origThen` so
  // `await` and `.then()` allocate 0 JS wrapper closures in scripts that do not use `nextTick`.
  // When a script uses `process.nextTick` (or calls `__slice_enable_next_tick_hook()`),
  // `Promise.prototype.then` is hooked to `__wrappedThen` so `nextTick` callbacks always
  // drain before any `.then()` or `queueMicrotask` handler in the same turn.
  var __ntQ = [];
  var __ntH = 0;
  var __qmQ = [];
  var __qmH = 0;
  var __mtS = false;
  var __ntHooked = false;
  var __alsWrap = null;
  var __origThen = Promise.prototype.then;

  function __drainNt() {
    while (__ntH < __ntQ.length) {
      var n = __ntQ[__ntH];
      __ntQ[__ntH++] = undefined;
      if (n.a) n.f.apply(undefined, n.a);
      else n.f();
    }
    __ntQ.length = 0;
    __ntH = 0;
  }

  function __wrappedThen(onF, onR) {
    var wF = typeof onF === "function" ? function(v) {
      if (__ntH < __ntQ.length) __drainNt();
      return onF(v);
    } : onF;
    var wR = typeof onR === "function" ? function(e) {
      if (__ntH < __ntQ.length) __drainNt();
      return onR(e);
    } : onR;
    return __origThen.call(this, wF, wR);
  }

  function __setNextTickHook(enable) {
    if (enable && !__ntHooked) {
      __ntHooked = true;
      Promise.prototype.then = __wrappedThen;
    } else if (!enable && __ntHooked) {
      __ntQ.length = 0;
      __ntH = 0;
      __ntHooked = false;
      if (Promise.prototype.then === __wrappedThen) {
        Promise.prototype.then = __origThen;
      }
    }
  }

  function __resetMt() {
    __ntQ.length = 0;
    __ntH = 0;
    __qmQ.length = 0;
    __qmH = 0;
    __mtS = false;
  }

  function __ctl(op, flag) {
    if (op === 0) {
      __ntQ.length = 0;
      __ntH = 0;
      __qmQ.length = 0;
      __qmH = 0;
      __mtS = false;
    } else if (op === 1) {
      __setDetMode(flag);
    } else if (op === 2) {
      __syncProcessEnv(flag);
    } else if (op === 3) {
      __setNextTickHook(flag);
    } else if (op === 4) {
      __wu.length = 0;
    } else if (op === 5) {
      var s = globalThis.__slice_active_http_server;
      if (s && typeof s._dispatchActiveHttpBridge === "function") {
        s._dispatchActiveHttpBridge();
      }
    } else if (op === 6) {
      if (typeof globalThis.__slice_reset_fs_watchers === "function") {
        globalThis.__slice_reset_fs_watchers();
      }
    }
  }

  function __setAlsWrap(wrapFn) {
    __alsWrap = wrapFn || null;
  }

  function __schedMt() {
    if (__mtS) return;
    __mtS = true;
    __origThen.call(Promise.resolve(), __drainMt);
  }

  function __drainMt() {
    while (__ntH < __ntQ.length || __qmH < __qmQ.length) {
      if (__ntH < __ntQ.length) {
        __drainNt();
      }
      if (__qmH < __qmQ.length) {
        var q = __qmQ[__qmH];
        __qmQ[__qmH++] = undefined;
        if (__qmH >= __qmQ.length) {
          __qmQ.length = 0;
          __qmH = 0;
        }
        q();
      }
    }
    __mtS = false;
    if (__ntH < __ntQ.length || __qmH < __qmQ.length) __schedMt();
  }

  globalThis.process.nextTick = function(cb) {
    if (typeof cb !== "function") {
      throw new TypeError("process.nextTick requires a callback function");
    }
    if (!__ntHooked) {
      __ntHooked = true;
      Promise.prototype.then = __wrappedThen;
    }
    var a = undefined;
    if (arguments.length > 1) {
      a = [];
      for (var i = 1; i < arguments.length; i++) a.push(arguments[i]);
    }
    __ntQ.push({ f: __alsWrap ? __alsWrap(cb) : cb, a: a });
    __schedMt();
  };

  globalThis.queueMicrotask = function(cb) {
    if (typeof cb !== "function") {
      throw new TypeError("queueMicrotask requires a callback function");
    }
    __qmQ.push(__alsWrap ? __alsWrap(cb) : cb);
    __schedMt();
  };

  function __Timeout(id) {
    this._id = id;
    this._refed = true;
  }
  __Timeout.prototype.unref = function() {
    this._refed = false;
    __slice_timer_ctl(this._id, 2);
    return this;
  };
  __Timeout.prototype.ref = function() {
    this._refed = true;
    __slice_timer_ctl(this._id, 1);
    return this;
  };
  __Timeout.prototype.hasRef = function() {
    return this._refed;
  };
  __Timeout.prototype.refresh = function() {
    __slice_timer_ctl(this._id, 3);
    return this;
  };
  __Timeout.prototype[Symbol.toPrimitive] = function() {
    return this._id;
  };
  __Timeout.prototype.valueOf = function() {
    return this._id;
  };

  globalThis.setTimeout = function(cb, ms) {
    var a = undefined;
    if (arguments.length > 2) {
      a = [];
      for (var i = 2; i < arguments.length; i++) a.push(arguments[i]);
    }
    return new __Timeout(__slice_timer_set(cb, Number(ms) || 0, false, a));
  };
  globalThis.clearTimeout = function(id) {
    if (id == null) return;
    __slice_timer_ctl(typeof id === "object" ? (id._id | 0) : (Number(id) || 0), 0);
  };
  globalThis.setInterval = function(cb, ms) {
    var a = undefined;
    if (arguments.length > 2) {
      a = [];
      for (var i = 2; i < arguments.length; i++) a.push(arguments[i]);
    }
    return new __Timeout(__slice_timer_set(cb, Number(ms) || 0, true, a));
  };
  globalThis.clearInterval = globalThis.clearTimeout;
  globalThis.setImmediate = function(cb) {
    if (typeof cb !== "function") {
      throw new TypeError("setImmediate requires a callback function");
    }
    var a = undefined;
    if (arguments.length > 1) {
      a = [];
      for (var i = 1; i < arguments.length; i++) a.push(arguments[i]);
    }
    return new __Timeout(__slice_immediate_set(cb, a));
  };
  globalThis.clearImmediate = globalThis.clearTimeout;

  function __toU8(input) {
    if (input === undefined || input === null) return new Uint8Array(0);
    if (input instanceof Uint8Array) return input;
    if (input instanceof ArrayBuffer) return new Uint8Array(input);
    if (input.buffer instanceof ArrayBuffer) {
      return new Uint8Array(input.buffer, input.byteOffset || 0, input.byteLength);
    }
    if (input._isBlob && input._u8 instanceof Uint8Array) return input._u8;
    if (typeof input === "string") return __slice_text_encode(input);
    if (Array.isArray(input)) return new Uint8Array(input);
    return __slice_text_encode(String(input));
  }

  function __concatU8(chunks) {
    if (chunks.length === 0) return new Uint8Array(0);
    if (chunks.length === 1) return new Uint8Array(chunks[0]);
    var total = 0;
    for (var i = 0; i < chunks.length; i++) total += chunks[i].byteLength;
    var out = new Uint8Array(total);
    var off = 0;
    for (var j = 0; j < chunks.length; j++) {
      out.set(chunks[j], off);
      off += chunks[j].byteLength;
    }
    return out;
  }

  function __tMod() {
    return __sliceBuiltins["slice:test"] || __hostLoadBuiltin("slice:test");
  }
  globalThis.describe = function(n, f) { return __tMod().describe(n, f); };
  globalThis.test = globalThis.it = function(n, f, o) { return __tMod().test(n, f, o); };
  globalThis.beforeEach = function(f) { return __tMod().beforeEach(f); };
  globalThis.afterEach = function(f) { return __tMod().afterEach(f); };
  globalThis.expect = function(v) { return __tMod().expect(v); };

  function __drainWu() {
    if (__wu.length === 0) return;
    try {
      while (__wu.length > 0) {
        var f = __wu.shift();
        if (typeof f === "function") f();
      }
    } finally {
      __wu.length = 0;
    }
  }
  var __sliceKv = Object.freeze({
    get: function(k) { return __slice_kv_get(String(k)); },
    set: function(k, v, ttl) {
      return __slice_kv_set(String(k), typeof v === "string" ? v : JSON.stringify(v), ttl || 0);
    },
    del: function(k) { return __slice_kv_del(String(k)); },
    incr: function(k, d) { return __slice_kv_incr(String(k), d === undefined ? 1 : Number(d)); }
  });
  var __sliceApi = {
    request: function() {
      var t = __slice_http_tenant();
      return {
        method: __slice_http_method(),
        path: __slice_http_path(),
        query: __slice_http_query(),
        tenant: t,
        tenantId: t,
        body: __slice_http_body(),
        header: __slice_http_header
      };
    },
    respond: function(s, b, ct) {
      if (
        b !== null &&
        typeof b === "object" &&
        (b instanceof Uint8Array || b instanceof ArrayBuffer || (b.buffer instanceof ArrayBuffer))
      ) {
        return __slice_http_respond(s, __toU8(b), ct || "application/octet-stream", "");
      }
      return __slice_http_respond(
        s,
        typeof b === "string" ? b : JSON.stringify(b),
        ct || "application/json",
        ""
      );
    },
    streamSSE: function(src, init) {
      if (!__sliceLazyImpls.streamSSE) __loadShard(10);
      return __sliceLazyImpls.streamSSE(src, init);
    },
    fetchSync: function(input, init) {
      if (!__sliceLazyImpls.fetchSync) __loadShard(10);
      return __sliceLazyImpls.fetchSync(input, init);
    },
    mockFetch: function(a, b, c) {
      if (!__sliceLazyImpls.mockFetch) __loadShard(10);
      return __sliceLazyImpls.mockFetch(a, b, c);
    },
    mockWebSocket: function(urlPattern, handlerOrSpec) {
      if (!__sliceLazyImpls.mockWebSocket) __loadShard(7);
      return __sliceLazyImpls.mockWebSocket(urlPattern, handlerOrSpec);
    },
    onWebSocket: function(handler) {
      if (!__sliceLazyImpls.onWebSocket) __loadShard(7);
      return __sliceLazyImpls.onWebSocket(handler);
    },
    upgradeWebSocket: function(handlerOrOpts) {
      if (!__sliceLazyImpls.upgradeWebSocket) __loadShard(7);
      return __sliceLazyImpls.upgradeWebSocket(handlerOrOpts);
    },
    connect: function(addr, opts) {
      if (!__sliceLazyImpls.connect) __loadShard(8);
      return __sliceLazyImpls.connect(addr, opts);
    },
    mockSocket: function(addr, spec) {
      if (!__sliceLazyImpls.mockSocket) __loadShard(8);
      return __sliceLazyImpls.mockSocket(addr, spec);
    },
    waitUntil: function(f) {
      __wu.push(f);
      __hostMarkWaitUntil();
    },
    kv: __sliceKv,
    checkpoint: function() { return __slice_checkpoint(); },
    restore: function(id) { return __slice_restore(Number(id)); },
    releaseCheckpoint: function(id) { return __slice_release_checkpoint(Number(id)); },
    evalSandbox: function(code, opts) {
      return __slice_eval_sandbox(String(code), opts);
    },
    serve: function(optsOrHandler, maybeHandler) {
      __loadShard(1);
      __loadShard(11);
      var handler = typeof optsOrHandler === "function" ? optsOrHandler : (typeof maybeHandler === "function" ? maybeHandler : (optsOrHandler && typeof optsOrHandler.fetch === "function" ? optsOrHandler : null));
      var o = (optsOrHandler && typeof optsOrHandler === "object") ? optsOrHandler : {};
      var port = Number(o.port) || 8787;
      var hostname = String(o.hostname || o.host || "127.0.0.1");
      if (handler) {
        globalThis.__slice_active_http_server = {
          _handler: handler,
          _dispatchActiveHttpBridge: function() {
            __dispatchFetch(handler);
          }
        };
        if (__hostHttpIsActive()) {
          __dispatchFetch(handler);
        }
      }
      if (typeof o.onListen === "function") {
        queueMicrotask(function() { o.onListen({ port: port, hostname: hostname }); });
      }
      return {
        port: port,
        hostname: hostname,
        addr: { transport: "tcp", hostname: hostname, port: port },
        finished: Promise.resolve(),
        stop: function() { globalThis.__slice_active_http_server = null; },
        shutdown: function() { globalThis.__slice_active_http_server = null; return Promise.resolve(); },
        ref: function() {},
        unref: function() {}
      };
    },
    testSummary: function() { return __tMod().summary(); },
    resetTests: function() { return __tMod().reset(); }
  };
  var __sliceExtProxy = null;
  var __sliceExtEmpty = Object.freeze(Object.create(null));
  function __makeSliceExtNs(extName) {
    return new Proxy(__sliceExtEmpty, {
      get: function(_t, methodProp) {
        if (typeof methodProp === "symbol") return undefined;
        var m = String(methodProp);
        return Object.freeze(function(arg) {
          return __hostExtCall(extName, m, arg);
        });
      },
      set: function() { return false; },
      defineProperty: function() { return false; },
      deleteProperty: function() { return false; },
      setPrototypeOf: function() { return false; }
    });
  }
  Object.defineProperty(__sliceApi, "ext", {
    get: function() {
      if (__sliceExtProxy === null) {
        __sliceExtProxy = new Proxy(__sliceExtEmpty, {
          get: function(_t, extProp) {
            if (typeof extProp === "symbol") return undefined;
            return __makeSliceExtNs(String(extProp));
          },
          set: function() { return false; },
          defineProperty: function() { return false; },
          deleteProperty: function() { return false; },
          setPrototypeOf: function() { return false; }
        });
      }
      return __sliceExtProxy;
    },
    enumerable: true,
    configurable: false
  });
  __sliceApi.hostCall = Object.freeze(function(name, payload) {
    if (typeof name !== "string" || !name) {
      return Promise.reject(new TypeError("Slice.hostCall(name, payload): name must be a non-empty string"));
    }
    try {
      var res = __hostExtCall("__host_rpc", "invoke", {
        name: name,
        payload: payload === undefined ? null : payload
      });
      return Promise.resolve(res);
    } catch (e) {
      return Promise.reject(e);
    }
  });
  Object.freeze(__sliceApi);
  Object.defineProperty(globalThis, "Slice", {
    value: __sliceApi,
    writable: false,
    enumerable: true,
    configurable: false
  });
  globalThis.Deno = globalThis.Deno || { serve: __sliceApi.serve };
  globalThis.Bun = globalThis.Bun || { serve: __sliceApi.serve };

  var __sliceBuiltins = Object.create(null);
  const __casMiss = Symbol("cas_miss");
  function __modNotFound(id, isEsm) {
    var s = String(id);
    var e = new Error(
      "Cannot find " + (isEsm ? "package" : "module") + " '" + s +
      "' (no node_modules in this sandbox; built-in modules: node:fs, node:path, node:crypto, node:buffer, node:url, node:util, node:events, node:stream, node:http, node:zlib, node:os, node:timers, node:assert, node:process, node:vm, node:worker_threads, slice:test)"
    );
    e.code = isEsm ? "ERR_MODULE_NOT_FOUND" : "MODULE_NOT_FOUND";
    throw e;
  }
  function __cjsRequire(id) {
    const b = __sliceBuiltins[id];
    if (b !== undefined) return b;
    if (__hostCasRequire !== null) {
      const m = __hostCasRequire(id);
      if (m !== __casMiss) return m;
    }
    const loaded = __hostLoadBuiltin(id);
    if (loaded !== undefined) return loaded;
    __modNotFound(id, false);
  }
  function __esmRequire(id) {
    try {
      return __cjsRequire(id);
    } catch (e) {
      if (e && e.code === "MODULE_NOT_FOUND") {
        e.code = "ERR_MODULE_NOT_FOUND";
      }
      throw e;
    }
  }
  globalThis.require = __cjsRequire;
  globalThis.escape = function(str) {
    var s = String(str), out = "";
    for (var i = 0; i < s.length; i++) {
      var c = s.charCodeAt(i);
      if ((c >= 48 && c <= 57) || (c >= 64 && c <= 90) || (c >= 97 && c <= 122) || c === 42 || c === 43 || c === 45 || c === 46 || c === 47 || c === 95) {
        out += s.charAt(i);
      } else if (c < 256) {
        var h = c.toString(16).toUpperCase();
        out += "%" + (h.length < 2 ? "0" + h : h);
      } else {
        var u = c.toString(16).toUpperCase();
        while (u.length < 4) u = "0" + u;
        out += "%u" + u;
      }
    }
    return out;
  };
  globalThis.unescape = function(str) {
    var s = String(str);
    if (s.indexOf("%") === -1) return s;
    return s.replace(/%u([0-9a-fA-F]{4})|%([0-9a-fA-F]{2})/g, function(_, u4, x2) {
      return String.fromCharCode(parseInt(u4 || x2, 16));
    });
  };
  var __errStackDesc = Object.getOwnPropertyDescriptor(Error.prototype, "stack");
  if (__errStackDesc && __errStackDesc.get) {
    var __origStackGet = __errStackDesc.get;
    Object.defineProperty(Error.prototype, "stack", {
      get: function() {
        var raw = __origStackGet.call(this);
        var str = raw ? String(raw) : "";
        var mapped = typeof __hostMapErrorStack === "function" ? __hostMapErrorStack(str) : str;
        var name = (this && this.name) ? String(this.name) : "Error";
        var msg = (this && this.message) ? String(this.message) : "";
        var hdr = msg ? (name + ": " + msg) : name;
        if (mapped.indexOf(hdr) === 0) return mapped;
        return mapped ? (hdr + "\n" + mapped) : hdr;
      },
      set: __errStackDesc.set,
      configurable: true,
      enumerable: false
    });
  }
  var __origArrFill = Array.prototype.fill;
  var __sliceArrFill = function(v, s, e) {
    var len = this ? (this.length >>> 0) : 0;
    if (len > 64) {
      var st = s === undefined ? 0 : (s < 0 ? Math.max(len + Number(s), 0) : Math.min(Number(s), len));
      var en = e === undefined ? len : (e < 0 ? Math.max(len + Number(e), 0) : Math.min(Number(e), len));
      var cnt = en > st ? (en - st) : 0;
      if (cnt > 64) __hostChargeMem(cnt * 8, Math.floor(cnt / 16) + 1);
    }
    return __origArrFill.apply(this, arguments);
  };
  Object.defineProperty(Array.prototype, "fill", {
    value: __sliceArrFill,
    writable: true,
    configurable: true,
    enumerable: false
  });
  var __origStrRepeat = String.prototype.repeat;
  var __sliceStrRepeat = function(count) {
    var n = Number(count) || 0;
    var bytes = String(this).length * (n > 0 ? Math.floor(n) : 0);
    if (bytes > 64) __hostChargeMem(bytes, Math.floor(bytes / 64) + 1);
    return __origStrRepeat.call(this, count);
  };
  Object.defineProperty(String.prototype, "repeat", {
    value: __sliceStrRepeat,
    writable: true,
    configurable: true,
    enumerable: false
  });
  Object.defineProperty(Number.prototype, "toLocaleString", {
    value: function(locales, options) {
      __loadShard(18);
      return Number.prototype.toLocaleString.call(this, locales, options);
    },
    writable: true,
    configurable: true,
    enumerable: false
  });
  Object.defineProperty(Date.prototype, "toLocaleString", {
    value: function(locales, options) {
      __loadShard(18);
      return Date.prototype.toLocaleString.call(this, locales, options);
    },
    writable: true,
    configurable: true,
    enumerable: false
  });
  Object.defineProperty(Date.prototype, "toLocaleDateString", {
    value: function(locales, options) {
      __loadShard(18);
      return Date.prototype.toLocaleDateString.call(this, locales, options);
    },
    writable: true,
    configurable: true,
    enumerable: false
  });
  Object.defineProperty(Date.prototype, "toLocaleTimeString", {
    value: function(locales, options) {
      __loadShard(18);
      return Date.prototype.toLocaleTimeString.call(this, locales, options);
    },
    writable: true,
    configurable: true,
    enumerable: false
  });
  Object.defineProperty(String.prototype, "localeCompare", {
    value: function(that, locales, options) {
      __loadShard(18);
      return String.prototype.localeCompare.call(this, that, locales, options);
    },
    writable: true,
    configurable: true,
    enumerable: false
  });
  var __origObjToStr = Object.prototype.toString;
  var __origObjValOf = Object.prototype.valueOf;
  var __origObjHasOwn = Object.prototype.hasOwnProperty;
  var __origArrPush = Array.prototype.push;
  var __origArrPop = Array.prototype.pop;
  var __origArrSlice = Array.prototype.slice;
  var __origFnCall = Function.prototype.call;
  var __origFnApply = Function.prototype.apply;
  var __origFnBind = Function.prototype.bind;
  var __origStrSlice = String.prototype.slice;
  var __origPromiseCatch = Promise.prototype.catch;
  var __origU8Subarray = Uint8Array.prototype.subarray;
  __slice_capture_ses_sigs(0);
  function __checkSes() {
    if (
      Object.prototype.toString !== __origObjToStr ||
      Object.prototype.valueOf !== __origObjValOf ||
      Object.prototype.hasOwnProperty !== __origObjHasOwn
    ) {
      return "Object.prototype";
    }
    if (
      Array.prototype.push !== __origArrPush ||
      Array.prototype.pop !== __origArrPop ||
      Array.prototype.slice !== __origArrSlice ||
      Array.prototype.fill !== __sliceArrFill
    ) {
      return "Array.prototype";
    }
    if (
      Function.prototype.call !== __origFnCall ||
      Function.prototype.apply !== __origFnApply ||
      Function.prototype.bind !== __origFnBind
    ) {
      return "Function.prototype";
    }
    if (
      String.prototype.slice !== __origStrSlice ||
      String.prototype.repeat !== __sliceStrRepeat
    ) {
      return "String.prototype";
    }
    if ((!__ntHooked && Promise.prototype.then !== __origThen) || Promise.prototype.catch !== __origPromiseCatch) {
      return "Promise.prototype";
    }
    if (Uint8Array.prototype.subarray !== __origU8Subarray) {
      return "Uint8Array.prototype";
    }
    return "";
  }
  Object.defineProperties(globalThis, {
    __slice_to_esm: { value: __toEsm, writable: false, enumerable: false, configurable: false },
    __slice_export_star: { value: __exportStar, writable: false, enumerable: false, configurable: false },
    __slice_mark_lazy_inited: { value: __markLazyInited, writable: false, enumerable: false, configurable: false },
    __slice_dispatch_fetch: { value: __dispatchFetch, writable: false, enumerable: false, configurable: false },
    __slice_set_als_wrap: { value: __setAlsWrap, writable: false, enumerable: false, configurable: false },
    __slice_toU8: { value: __toU8, writable: false, enumerable: false, configurable: false },
    __slice_concatU8: { value: __concatU8, writable: false, enumerable: false, configurable: false },
    __slice_builtins: { value: __sliceBuiltins, writable: false, enumerable: false, configurable: false },
    __slice_cas_miss: { value: __casMiss, writable: false, enumerable: false, configurable: false },
    __slice_cjs_require: { value: __cjsRequire, writable: false, enumerable: false, configurable: false },
    __slice_esm_require: { value: __esmRequire, writable: false, enumerable: false, configurable: false },
    __slice_reg_lazy: { value: __regLazy, writable: false, enumerable: false, configurable: false },
    __slice_check_ses: { value: __checkSes, writable: false, enumerable: false, configurable: false },
    __slice_sync_process_env: { value: __syncProcessEnv, writable: false, enumerable: false, configurable: false },
    __slice_set_det_mode: { value: __setDetMode, writable: false, enumerable: false, configurable: false },
    __slice_set_next_tick_hook: { value: __setNextTickHook, writable: false, enumerable: false, configurable: false },
    __slice_reset_mt: { value: __resetMt, writable: false, enumerable: false, configurable: false },
    __slice_ctl: { value: __ctl, writable: false, enumerable: false, configurable: false },
    __slice_drain_wu: { value: __drainWu, writable: false, enumerable: false, configurable: false }
  });
})();

