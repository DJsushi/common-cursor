//! LAN discovery over mDNS (service `common-cursor`). A hosting daemon puts its session id and
//! name in the endpoint's user data; every daemon collects what it sees on the LAN.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use cc_core::DeviceId;
use cc_core::session::SessionId;
use iroh::endpoint_info::UserData;
use iroh::{Endpoint, EndpointAddr};
use iroh_mdns_address_lookup::{DiscoveryEvent, MdnsAddressLookup};
use n0_future::StreamExt;
use tracing::debug;

use crate::endpoint::device_id;

/// mDNS service name.
pub const SERVICE: &str = "common-cursor";

/// What a hosting device advertises.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanAd {
    /// Session id.
    pub session: SessionId,
    /// Session display name.
    pub name: String,
}

impl LanAd {
    /// Encode as endpoint user data: `<session hex>:<name>`, the name cut to fit (so this is
    /// always `Some`).
    #[must_use]
    pub fn to_user_data(&self) -> Option<UserData> {
        let mut s = format!("{}:", self.session);
        for c in self.name.chars() {
            if s.len() + c.len_utf8() > UserData::MAX_LENGTH {
                break;
            }
            s.push(c);
        }
        UserData::try_from(s).ok()
    }

    /// Decode endpoint user data from [`to_user_data`](Self::to_user_data).
    #[must_use]
    pub fn parse(data: &str) -> Option<Self> {
        let (hex, name) = data.split_once(':')?;
        if hex.len() != 32 {
            return None;
        }
        let mut id = [0u8; 16];
        for (i, b) in id.iter_mut().enumerate() {
            *b = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(Self {
            session: SessionId(id),
            name: name.to_owned(),
        })
    }
}

/// Advertise `ad` on the LAN, or stop advertising a session (`None`).
pub fn advertise(ep: &Endpoint, ad: Option<&LanAd>) {
    ep.set_user_data_for_address_lookup(ad.and_then(LanAd::to_user_data));
}

/// Sessions seen on the LAN, kept current in the background.
#[derive(Clone, Debug)]
pub struct Lan {
    /// Hosts currently advertising a session.
    found: Arc<Mutex<BTreeMap<DeviceId, (EndpointAddr, LanAd)>>>,
}

impl Lan {
    /// Start mDNS on `ep` (advertising it and collecting peers).
    ///
    /// # Errors
    /// No usable network for mDNS, or the endpoint is closed.
    pub async fn start(ep: &Endpoint) -> anyhow::Result<Self> {
        let mdns = MdnsAddressLookup::builder()
            .service_name(SERVICE)
            .build(ep.id())?;
        ep.address_lookup()?.add(mdns.clone());
        let found = Arc::new(Mutex::new(BTreeMap::new()));
        let mut events = mdns.subscribe().await;
        let map = Arc::clone(&found);
        tokio::spawn(async move {
            while let Some(ev) = events.next().await {
                let mut m = map
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match ev {
                    DiscoveryEvent::Discovered { endpoint_info, .. } => {
                        let id = device_id(endpoint_info.endpoint_id);
                        match endpoint_info
                            .data
                            .user_data()
                            .and_then(|u| LanAd::parse(u.as_ref()))
                        {
                            Some(ad) => {
                                debug!(host = %id, name = %ad.name, "LAN session found");
                                m.insert(id, (endpoint_info.to_endpoint_addr(), ad));
                            }
                            None => {
                                m.remove(&id);
                            }
                        }
                    }
                    DiscoveryEvent::Expired { endpoint_id } => {
                        m.remove(&device_id(endpoint_id));
                    }
                    _ => {}
                }
            }
        });
        Ok(Self { found })
    }

    /// Every session currently advertised on the LAN.
    #[must_use]
    pub fn sessions(&self) -> Vec<(DeviceId, EndpointAddr, LanAd)> {
        self.found
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(id, (addr, ad))| (*id, addr.clone(), ad.clone()))
            .collect()
    }

    /// The session advertised by `host`.
    #[must_use]
    pub fn find(&self, host: DeviceId) -> Option<(EndpointAddr, LanAd)> {
        self.found
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&host)
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ad_round_trips_and_long_names_are_cut() {
        let ad = LanAd {
            session: SessionId([0xab; 16]),
            name: "office: 2nd floor".into(),
        };
        assert_eq!(LanAd::parse(ad.to_user_data().unwrap().as_ref()), Some(ad));
        let long = LanAd {
            session: SessionId([1; 16]),
            name: "é".repeat(300),
        };
        let data = long.to_user_data().unwrap();
        assert!(data.as_ref().len() <= UserData::MAX_LENGTH);
        assert!(LanAd::parse(data.as_ref()).unwrap().name.starts_with("éé"));
        assert_eq!(LanAd::parse("nonsense"), None);
        assert_eq!(LanAd::parse("zz:name"), None);
    }
}
