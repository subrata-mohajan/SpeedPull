//! Lists the networks a download can use: up, with a gateway, not loopback.

use std::net::IpAddr;

use netdev::interface::types::InterfaceType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    Ethernet,
    WiFi,
    Cellular,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    /// Adapter id + "/" + gateway MAC: the same Wi-Fi card on another router is another network.
    pub id: String,
    pub name: String,
    pub kind: NetKind,
    pub local_ip: IpAddr,
    /// Windows marks it as metered (phone tether, cellular, user-set): off by default to protect data plans.
    pub metered: bool,
}

fn kind_from(t: InterfaceType) -> NetKind {
    match t {
        InterfaceType::Ethernet
        | InterfaceType::GigabitEthernet
        | InterfaceType::FastEthernetT
        | InterfaceType::FastEthernetFx => NetKind::Ethernet,
        InterfaceType::Wireless80211 => NetKind::WiFi,
        InterfaceType::Wwanpp | InterfaceType::Wwanpp2 => NetKind::Cellular,
        _ => NetKind::Other,
    }
}

/// VPN, tunnel and virtual-machine adapters: never used as an extra network (it would bypass a VPN).
fn is_virtual(t: InterfaceType, name: &str) -> bool {
    // Not "hyper-v": a VM's own NIC is "Microsoft Hyper-V Network Adapter"; the host's switches are caught
    // by "vethernet"/"virtual".
    const MARKS: [&str; 13] = [
        "virtual",
        "vpn",
        "tap-",
        "wireguard",
        "vethernet",
        "vmware",
        "virtualbox",
        "loopback",
        "tailscale",
        "zerotier",
        "npcap",
        "wintun",
        "tunnel",
    ];
    let n = name.to_ascii_lowercase();
    matches!(t, InterfaceType::Tunnel | InterfaceType::Ppp) || MARKS.iter().any(|m| n.contains(m))
}

/// "{4D36E972-...}" and "4d36e972-..." compare equal.
fn norm_guid(s: &str) -> String {
    s.trim_matches(|c| c == '{' || c == '}').to_ascii_lowercase()
}

pub fn list_networks() -> Vec<Network> {
    let metered = metered_adapters();
    netdev::get_interfaces()
        .into_iter()
        .filter(|i| i.is_up() && !i.is_loopback())
        .filter(|i| {
            let label =
                format!("{} {}", i.friendly_name.as_deref().unwrap_or(""), i.description.as_deref().unwrap_or(""));
            !is_virtual(i.if_type, &label)
        })
        .filter_map(|i| {
            let gw = i.gateway.as_ref()?;
            let v4 = i.ipv4.iter().map(|n| IpAddr::V4(n.addr())).find(|ip| !ip.is_loopback());
            let v6 = i
                .ipv6
                .iter()
                .map(|n| n.addr())
                .find(|ip| ip.segments()[0] & 0xffc0 != 0xfe80 && !ip.is_loopback())
                .map(IpAddr::V6);
            let local_ip = v4.or(v6)?;
            let adapter = norm_guid(&i.name);
            Some(Network {
                id: format!("{adapter}/{}", gw.mac_addr.to_string().to_ascii_lowercase()),
                name: i.friendly_name.clone().unwrap_or_else(|| i.name.clone()),
                kind: kind_from(i.if_type),
                local_ip,
                metered: metered.contains(&adapter),
            })
        })
        .collect()
}

/// Lower-case adapter GUIDs Windows reports as metered.
#[cfg(windows)]
fn metered_adapters() -> Vec<String> {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let mut out = Vec::new();
    let Ok(profiles) = NetworkInformation::GetConnectionProfiles() else { return out };
    for p in profiles {
        let cost = p.GetConnectionCost().and_then(|c| c.NetworkCostType());
        let id = p.NetworkAdapter().and_then(|a| a.NetworkAdapterId());
        if let (Ok(cost), Ok(id)) = (cost, id) {
            if cost != NetworkCostType::Unrestricted {
                out.push(norm_guid(&format!("{id:?}")));
            }
        }
    }
    out
}

#[cfg(not(windows))]
fn metered_adapters() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use netdev::interface::types::InterfaceType;

    #[test]
    fn kind_mapping() {
        assert_eq!(kind_from(InterfaceType::Ethernet), NetKind::Ethernet);
        assert_eq!(kind_from(InterfaceType::Wireless80211), NetKind::WiFi);
        assert_eq!(kind_from(InterfaceType::Wwanpp), NetKind::Cellular);
        assert_eq!(kind_from(InterfaceType::Wwanpp2), NetKind::Cellular);
        assert_eq!(kind_from(InterfaceType::Tunnel), NetKind::Other);
    }

    #[test]
    fn hyperv_guest_nic_is_real_but_host_switch_is_virtual() {
        // Inside a Hyper-V/Azure VM this synthetic NIC is the only real network.
        assert!(!is_virtual(InterfaceType::Ethernet, "Ethernet Microsoft Hyper-V Network Adapter"));
        assert!(is_virtual(InterfaceType::Ethernet, "vEthernet (Default Switch) Hyper-V Virtual Ethernet Adapter"));
        assert!(is_virtual(InterfaceType::Ethernet, "Ethernet 2 VirtualBox Host-Only Ethernet Adapter"));
    }

    #[test]
    fn lists_at_least_one_real_network() {
        let nets = list_networks();
        assert!(!nets.is_empty(), "this PC has internet, so at least one network");
        for n in &nets {
            assert!(!n.local_ip.is_loopback(), "{n:?}");
            assert!(n.id.contains('/'), "id = adapter/gateway: {n:?}");
        }
    }

    #[test]
    fn virtual_adapters_are_skipped() {
        assert!(is_virtual(InterfaceType::Tunnel, "Some adapter"));
        assert!(is_virtual(InterfaceType::Ppp, "Dial-up"));
        assert!(is_virtual(InterfaceType::Ethernet, "WireGuard Tunnel"));
        assert!(is_virtual(InterfaceType::Ethernet, "TAP-Windows Adapter V9"));
        assert!(is_virtual(InterfaceType::Ethernet, "vEthernet (Default Switch)"));
        assert!(is_virtual(InterfaceType::Ethernet, "VMware Virtual Ethernet Adapter for VMnet8"));
        assert!(is_virtual(InterfaceType::Ethernet, "OpenVPN Data Channel Offload"));
        assert!(!is_virtual(InterfaceType::Ethernet, "Realtek PCIe GbE Family Controller"));
        assert!(!is_virtual(InterfaceType::Wireless80211, "Intel(R) Wi-Fi 6 AX201"));
    }

    #[test]
    fn guid_forms_match() {
        assert_eq!(norm_guid("{4D36E972-E325-11CE}"), norm_guid("4d36e972-e325-11ce"));
    }
}
