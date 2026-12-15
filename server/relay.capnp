using Workerd = import "/workerd/workerd.capnp";

# One process owns both namespaces. TLS and WebSocket upgrades are handled
# by the reverse proxy; no inspector or development server is exposed.
const config :Workerd.Config = (
  sockets = [(name = "http", address = "*:8080", http = (), service = "jam")],
  services = [
    (name = "jam", worker = (
      compatibilityDate = "2026-09-01",
      modules = [
        (name = "index.js", esModule = embed "build/index.js"),
        (name = "index_bg.wasm", wasm = embed "build/index_bg.wasm")
      ],
      bindings = [
        (name = "ROOMS", durableObjectNamespace = "Room"),
        (name = "STATS", durableObjectNamespace = "Stats")
      ],
      durableObjectNamespaces = [
        (className = "Room", uniqueKey = "jam-room", enableSql = true),
        (className = "Stats", uniqueKey = "jam-stats", enableSql = true)
      ],
      durableObjectStorage = (localDisk = "state")
    )),
    (name = "state", disk = (path = "/state", writable = true))
  ]
);
