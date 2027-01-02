//! The public server list for the sign-in screen: the client downloads it
//! once the Discover tab asks, and tells the certificate question about it.

use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use feat_connect::Discovery;
use gpui::{App, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::ClientHandle;
use owncord_client::platform::server_key_of;
use owncord_client::server_list::{ListedServer, PublicServers};
use owncord_client::settings::registry;

/// The list, unless the user turned it off.
pub(super) fn list(
    client: &ClientHandle,
    servers: &Arc<PublicServers>,
) -> Option<Rc<dyn Discovery>> {
    let on = client.settings().bool(registry::SERVER_DISCOVERY);
    on.then(|| {
        Rc::new(PublicList {
            client: client.clone(),
            servers: Arc::clone(servers),
        }) as Rc<dyn Discovery>
    })
}

struct PublicList {
    client: ClientHandle,
    servers: Arc<PublicServers>,
}

impl Discovery for PublicList {
    fn load(&self, cx: &mut App) -> Task<Option<Arc<[ListedServer]>>> {
        let (client, servers) = (self.client.clone(), Arc::clone(&self.servers));
        let task = spawn_tokio(
            cx,
            async move { servers.load(&client, SystemTime::now()).await },
        );
        cx.background_executor()
            .spawn(async move { task.await.ok().flatten() })
    }

    fn join(&self, server: &ListedServer) {
        self.servers.join(server);
    }

    fn listed(&self, address: &str, fingerprint: &str) -> Option<bool> {
        let key = server_key_of(address)?;
        self.servers.cert_matches(&key, fingerprint)
    }
}
