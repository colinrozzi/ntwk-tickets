// ntwk-tickets' root actor: the app itself. Its host grants it everything the app may reach, and it
// spawns its children with a share of that (each from the manifest beside its actor):
//
//   tickets-app
//     ├── ntwk-node       (ntwk's node/manifest.toml)
//     └── tickets-core    (core/manifest.toml): given the node
//
// It monitors each child. When one ends, it starts it again, and what depends on it after it: a new
// node means a new core. If it can't, or has too often, it panics: without one of them it isn't the
// app, and whoever keeps it up can start it afresh. It passes its host's peer calls to whichever
// core is running.
//
// Any Theater host can run it (ntwk-tickets, src/runtime.rs, or a keeper): it needs the handlers
// self, rpc, message-server, random, lifecycle, runtime (its children: the built-in packages
// ntwk-node and tickets-core, or wasms it's given, which a built_in_only grant refuses), filesystem
// (its home), keys (ntwk-me, ntwk-node-*) and tcp (listening where it syncs); one call of setup,
// whose arguments are text, or of setup-from, which takes the children's wasms too; and then
// ntwk:tickets/peers' add-peer, for each other core it hears of, and tick, every few seconds.

variant spawn-failure {
    bad-manifest(string),
    wasm-fetch(string),
    handler-registry(string),
    wasm-invalid(string),
    interface-mismatch(string),
    missing-interface(string),
    missing-metadata(string),
    init-failed(string),
    child-panicked(string),
    child-stopped(string),
    timeout(string),
    internal(string),
}

variant runtime-error {
    permission-denied(string),
    runtime-unavailable,
    actor-not-found(string),
    invalid-argument(string),
    spawn-failed(spawn-failure),
    internal(string),
}

// a peer: its key ("" until it has proved it), and the projects syncing with it
record connected {
    key: string,
    projects: list<string>,
}

imports {
    theater:simple/self {
        log: func(msg: string),
        self: func() -> string,
        panic: func(reason: string) -> result<_, string>,
    }
    theater:simple/rpc {
        call: func(actor-id: string, function: string, params: value, options: value) -> value,
    }
    theater:simple/runtime {
        spawn: func(manifest: string, init-state: option<value>, wasm-bytes: option<list<u8>>) -> result<string, runtime-error>,
        stop-actor: func(id: string) -> result<_, runtime-error>,
    }
    theater:simple/lifecycle {
        monitor: func(subject: string) -> result<_, string>,
    }
}

exports {
    theater:simple/actor.init: func(config: value) -> result<_, string>,

    // once, from its host: the app's home, a full path (its node's store goes in <home>/node),
    // where the core syncs (an address), and the manifest its node runs with (ntwk-host's
    // NODE_MANIFEST). Answers the core's id
    ntwk:tickets/app.setup: func(home: string, sync: string, node-manifest: string) -> result<string, string>,
    // the same, for an app that also writes for a runner's agents: its core gets the key ntwk-runner
    // too, which its host has to have granted
    ntwk:tickets/app.setup-as-runner: func(home: string, sync: string, node-manifest: string) -> result<string, string>,
    // and for an app that writes as the coordinator: its core signs everything with ntwk-coordinator,
    // which its host has to have granted too
    ntwk:tickets/app.setup-as-coordinator: func(home: string, sync: string, node-manifest: string) -> result<string, string>,
    // the same three for a host that has no ntwk-node or tickets-core built in: with the wasm of each, which
    // it's started again from too. Whoever calls has found them (by their pack: names, say)
    ntwk:tickets/app.setup-from: func(home: string, sync: string, node-manifest: string, node-wasm: list<u8>, core-wasm: list<u8>) -> result<string, string>,
    ntwk:tickets/app.setup-from-as-runner: func(home: string, sync: string, node-manifest: string, node-wasm: list<u8>, core-wasm: list<u8>) -> result<string, string>,
    ntwk:tickets/app.setup-from-as-coordinator: func(home: string, sync: string, node-manifest: string, node-wasm: list<u8>, core-wasm: list<u8>) -> result<string, string>,
    // the core running now (a restart makes a new one)
    ntwk:tickets/app.core: func() -> result<string, string>,

    // passed to the core
    ntwk:tickets/peers.add-peer: func(address: string) -> result<_, string>,
    ntwk:tickets/peers.tick: func() -> result<_, string>,
    ntwk:tickets/peers.connected: func() -> result<list<connected>, string>,
    ntwk:tickets/peers.status: func() -> result<string, string>,

    // a child ended
    theater:simple/lifecycle-handlers.handle-actor-event: func(subject: string, event-type: string, data: list<u8>) -> result<_, string>,
}
