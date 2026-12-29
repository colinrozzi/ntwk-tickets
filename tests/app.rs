//! The app from bytes: in a runtime that has none of its packages built in, its root is given its children's
//! wasms (`ntwk:tickets/app.setup-from`), as by whoever resolved their names.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ntwk_host::{call, theater, NODE_MANIFEST, NODE_WASM};
use theater::actor::ActorHandle;
use theater::config::actor_manifest::{FileSystemHandlerConfig, ManifestConfig};
use theater::config::permissions::RuntimePermissions;
use theater::handler::HandlerRegistry;
use theater::id::TheaterId;
use theater::messages::{default_init_state, TheaterCommand};
use theater::pack_bridge::Value;
use theater::utils::ResourceCache;
use theater_handler_keys::{KeysHandler, KeysHandlerConfig};
use theater_handler_message_server::{MessageRouter, MessageServerHandler};
use theater_handler_random::{RandomHandler, RandomHandlerConfig};
use theater_handler_tcp::{TcpHandler, TcpHandlerConfig};
use tokio::sync::{mpsc, oneshot};

const APP_WASM: &[u8] = include_bytes!("../app/target/wasm32-unknown-unknown/release/tickets_app.wasm");
const CORE_WASM: &[u8] = include_bytes!("../build/tickets-core.wasm");

/// What a spawner grants the app. Not `built_in_only`: its children's wasms are the spawner's
const GRANT: &str = r#"
name = "tickets-app"
version = "0.1.0"
package = "tickets-app"
handler = [
    { type = "self" },
    { type = "rpc" },
    { type = "message-server" },
    { type = "random" },
    { type = "lifecycle" },
    { type = "runtime" },
    { type = "filesystem", path = "{home}" },
    { type = "keys", keys = ["ntwk-me", "ntwk-node-*", "ntwk-runner", "ntwk-coordinator"] },
    { type = "tcp", allowed_listen = ["{sync}"] },
]
[permission_policy.runtime]
type = "restrict"
config = { children = true }
"#;

/// A runtime with no packages of its own, and the app's root in it, not set up
struct Host {
    commands: mpsc::UnboundedSender<TheaterCommand>,
    root: ActorHandle,
    home: tempfile::TempDir,
    _keys: tempfile::TempDir,
    sync: String,
}

impl Host {
    async fn new() -> Host {
        let (home, keys) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let sync = ntwk_syncer::free_address().unwrap();
        let (commands, rx) = mpsc::unbounded_channel();
        let children = RuntimePermissions { inspect: false, mutate: false, children: true, built_in_only: false };
        let files = FileSystemHandlerConfig { path: Some(home.path().into()), new_dir: None, allowed_commands: None };
        let mut registry = HandlerRegistry::new();
        registry.register(theater_handler_self::SelfHandler::new(theater_handler_self::SelfHostConfig {}, commands.clone(), None).with_show_logs(true));
        registry.register(theater_handler_rpc::RpcHandler::new(commands.clone()));
        registry.register(MessageServerHandler::new(None, MessageRouter::new()));
        registry.register(RandomHandler::new(RandomHandlerConfig::default()));
        registry.register(theater_handler_lifecycle::LifecycleHandler::new(commands.clone()));
        registry.register(theater_handler_filesystem::FileSystemHandler::new(files, None));
        registry.register(KeysHandler::new(KeysHandlerConfig { dir: Some(keys.path().into()) }));
        registry.register(TcpHandler::new(TcpHandlerConfig { allowed_listen: Some(vec![sync.clone()]), allowed_connect: None, ..Default::default() }));
        registry.register(theater_handler_runtime::RuntimeHandler::new(theater_handler_runtime::RuntimeHostConfig {}, Some(children)));
        let tx = commands.clone();
        tokio::spawn(async move {
            let mut rt = theater::theater_runtime::TheaterRuntime::new(tx, rx, registry, Arc::new(ResourceCache::new()), theater_native::TokioSpawn).await.unwrap();
            let _ = rt.run().await;
        });

        let grant = GRANT.replace("{home}", &path(home.path())).replace("{sync}", &sync);
        let (response_tx, id) = oneshot::channel();
        commands
            .send(TheaterCommand::SetupActor {
                wasm_bytes: APP_WASM.to_vec(),
                name: Some("tickets-app".into()),
                manifest: Some(ManifestConfig::from_toml_str(&grant).unwrap()),
                init_state: default_init_state(),
                response_tx,
                subscription_tx: None,
                parent_id: None,
            })
            .unwrap();
        let root = handle(&commands, id.await.unwrap().unwrap()).await.unwrap();
        call(&root, "theater:simple/actor.init", vec![]).await.unwrap();
        Host { commands, root, home, _keys: keys, sync }
    }

    /// Set the app up: answers its core's id
    async fn setup(&self, f: &str, node: &[u8], core: &[u8]) -> Result<String, String> {
        let args = vec![s(&path(self.home.path())), s(&self.sync), s(NODE_MANIFEST), Value::Bytes(node.to_vec()), Value::Bytes(core.to_vec())];
        call(&self.root, &format!("ntwk:tickets/app.{f}"), args).await.map(text)
    }

    /// Call the core the root is running now
    async fn core(&self, f: &str, args: Vec<Value>) -> Result<Value, String> {
        let id = text(call(&self.root, "ntwk:tickets/app.core", vec![]).await?);
        let core = handle(&self.commands, TheaterId::parse(&id).unwrap()).await.ok_or("the core's gone")?;
        call(&core, &format!("ntwk:tickets/core.{f}"), args).await
    }

    async fn tickets(&self) -> Vec<String> {
        titles(self.core("tickets", vec![]).await.unwrap())
    }

    /// Start a project, open a ticket in it, and wait until it's listed
    async fn opens(&self, title: &str) {
        let project = text(self.core("start", vec![s("ntwk"), Value::List { elem_type: theater::pack_bridge::ValueType::String, items: vec![] }]).await.unwrap());
        // it's known once the node has told the core
        self.until(|| self.core("open", vec![s(&project), s(title), s(""), s(""), Value::Bool(false)])).await;
        self.lists(title).await;
    }

    async fn lists(&self, title: &str) {
        self.until(|| async {
            let all = titles(self.core("tickets", vec![]).await?);
            if all == [title] { Ok(()) } else { Err(format!("{all:?}")) }
        })
        .await;
    }

    async fn until<T, F: std::future::Future<Output = Result<T, String>>>(&self, f: impl Fn() -> F) -> T {
        let mut last = String::new();
        for _ in 0..300 {
            match f().await {
                Ok(x) => return x,
                Err(e) => last = e,
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("never: {last}");
    }
}

async fn handle(commands: &mpsc::UnboundedSender<TheaterCommand>, id: TheaterId) -> Option<ActorHandle> {
    let (response_tx, rx) = oneshot::channel();
    commands.send(TheaterCommand::GetActorHandle { actor_id: id, response_tx }).unwrap();
    rx.await.unwrap()
}

fn path(p: &Path) -> String {
    std::fs::canonicalize(p).unwrap().to_string_lossy().into_owned()
}

fn s(x: &str) -> Value {
    Value::String(x.into())
}

fn text(v: Value) -> String {
    match v {
        Value::String(x) => x,
        other => panic!("not text: {other:?}"),
    }
}

fn titles(tickets: Value) -> Vec<String> {
    let Value::List { items, .. } = tickets else { panic!("not a list: {tickets:?}") };
    let title = |t| match t {
        Value::Record { fields, .. } => fields.into_iter().find(|(n, _)| n == "title").map(|(_, v)| text(v)).unwrap(),
        other => panic!("not a ticket: {other:?}"),
    };
    items.into_iter().map(title).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_app_runs_its_children_from_bytes_and_starts_them_again() {
    let host = Host::new().await;
    let args = vec![s(&path(host.home.path())), s(&host.sync), s(NODE_MANIFEST)];
    call(&host.root, "ntwk:tickets/app.setup", args).await.expect_err("this runtime has no ntwk-node of its own");

    let old = host.setup("setup-from", NODE_WASM, CORE_WASM).await.unwrap();
    assert!(host.tickets().await.is_empty());
    host.opens("x").await;

    // a core started again is of the same bytes
    let (response_tx, stopped) = oneshot::channel();
    host.commands.send(TheaterCommand::StopActor { actor_id: TheaterId::parse(&old).unwrap(), response_tx }).unwrap();
    stopped.await.unwrap().unwrap();
    host.lists("x").await;
    assert_ne!(text(call(&host.root, "ntwk:tickets/app.core", vec![]).await.unwrap()), old);
}

/// Each of the three writes with the key it says
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn from_bytes_it_signs_as_a_runner_or_the_coordinator_too() {
    let host = Host::new().await;
    host.setup("setup-from-as-coordinator", NODE_WASM, CORE_WASM).await.unwrap();
    assert_ne!(host.core("writer", vec![]).await.unwrap(), host.core("me", vec![]).await.unwrap());

    let host = Host::new().await;
    host.setup("setup-from-as-runner", NODE_WASM, CORE_WASM).await.unwrap();
    let project = text(host.core("start", vec![s("ntwk"), Value::List { elem_type: theater::pack_bridge::ValueType::String, items: vec![] }]).await.unwrap());
    // the runner's key is there to sign with, and is no member's
    let e = host.core("open", vec![s(&project), s("x"), s(""), s(""), Value::Bool(true)]).await.unwrap_err();
    assert!(e.contains("member"), "{e}");
}
