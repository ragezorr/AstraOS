use super::*;

#[test]
fn personal_keys_are_passed_verbatim_and_validated_for_the_selected_protocol() {
    let key = "  π : $ \\! ";
    let fields = security(0x500, key).unwrap();
    assert_eq!(<&str>::try_from(&fields["psk"]).unwrap(), key);
    assert_eq!(security(0x100, "1234567"), Err(WifiError::InvalidKey));
    assert_eq!(security(0x100, &"z".repeat(64)), Err(WifiError::InvalidKey));
    assert!(security(0x100, &"a".repeat(64)).is_ok());
    assert_eq!(security(0x200, key), Err(WifiError::Unsupported));
    let sae = security(0x400, "short").unwrap();
    assert_eq!(<&str>::try_from(&sae["key-mgmt"]).unwrap(), "sae");
}

#[test]
#[ignore = "requires a visible secured network and NetworkManager, read only"]
fn discover_access_point_on_host() {
    let bus = Connection::system().unwrap();
    let manager = Proxy::new(&bus, NM, ROOT, NM).unwrap();
    let networks = super::super::probe_wifi_networks(false);
    let network = networks.iter().find(|n| n.secured).unwrap();
    let (device, _, flags) = access_point(&bus, &manager, &network.ssid).unwrap();
    assert_ne!(flags, 0);
    let _ = saved_profile(&bus, &device, &network.ssid).unwrap();
}

#[test]
fn retry_matches_ssid_bytes_and_does_not_overwrite_an_enterprise_profile() {
    let ssid = " Lab:2 ";
    let bytes = zbus::zvariant::Value::from(ssid.as_bytes().to_vec())
        .try_into()
        .unwrap();
    let mut settings = Settings::from([
        (
            "connection".into(),
            Fields::from([("id".into(), text("Renamed"))]),
        ),
        (WIFI.into(), Fields::from([("ssid".into(), bytes)])),
        (
            SECURITY.into(),
            Fields::from([("key-mgmt".into(), text("wpa-psk"))]),
        ),
    ]);
    assert!(personal_profile(&settings, ssid));
    assert!(!personal_profile(&settings, "Renamed"));
    assert!(!personal_profile(&settings, ssid.trim()));
    settings
        .get_mut(SECURITY)
        .unwrap()
        .insert("key-mgmt".into(), text("wpa-eap"));
    assert!(!personal_profile(&settings, ssid));
}
