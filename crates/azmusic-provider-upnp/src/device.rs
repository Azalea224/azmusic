// SPDX-FileCopyrightText: 2026 Azalea224 and azmusic contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A device's description: whether it is a media server, what it is
//! called, and where its ContentDirectory service takes actions.
//!
//! Written from the UPnP/1.1 Device Architecture, section 2.3, and its
//! word on `URLBase` (which version 1.0 devices give and a control point
//! is to follow).
//!
//! A description is believed as little as the search answer that led to
//! it. The address actions go to is taken only if it comes out at the
//! number the description itself was fetched from ([`Home`]): a
//! `URLBase` or a `controlURL` may name another port of that computer,
//! and nothing else. A device that names another computer is no media
//! server as far as azmusic goes.

use url::Url;

use crate::address::Home;
use crate::ssdp::is_udn;
use crate::xml::{self, Element, Limits, clean};

/// A description is small and not deep: a root device, its services, and
/// maybe a few devices inside it.
const LIMITS: Limits = Limits {
    depth: 12,
    elements: 2_000,
    text: 2_048,
};

/// How long a server's name may be.
const MOST_NAME: usize = 80;

/// The most media servers that are taken from one description. A computer
/// that has several as a rule describes each on its own.
const MOST_DEVICES: usize = 8;

const MEDIA_SERVER: &str = "urn:schemas-upnp-org:device:MediaServer:";
const CONTENT_DIRECTORY: &str = "urn:schemas-upnp-org:service:ContentDirectory:";

/// A media server, as its description gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Device {
    /// Its own id, `uuid:…`, which stays when its address changes.
    pub(crate) udn: String,
    /// What it calls itself, made fit to show.
    pub(crate) name: String,
    /// Where this description was read.
    pub(crate) description: Url,
    /// Where its ContentDirectory service takes actions.
    pub(crate) control: Url,
    pub(crate) home: Home,
}

/// The media servers in a description that was fetched from `from`, the
/// root device first, [`MOST_DEVICES`] of them at most. Empty for anything that is not one.
pub(crate) fn read(text: &str, from: &Url) -> Vec<Device> {
    let Some(home) = Home::of(from) else {
        return Vec::new();
    };
    let Some(root) = xml::read(text, LIMITS)
        .root
        .filter(|root| root.name == "root")
    else {
        return Vec::new();
    };
    // Only a base at the same computer is one; any other is passed over,
    // and what it would have been the base of is read against the
    // description's own address.
    let base = root
        .text_of("URLBase")
        .and_then(|given| home.address(from, given))
        .unwrap_or_else(|| from.clone());
    let mut devices = Vec::new();
    if let Some(device) = root.child("device") {
        gather(device, home, from, &base, &mut devices);
    }
    devices
}

/// Adds the device, if it is a media server, and then those inside it.
/// How deep that goes is the tree's own limit.
fn gather(element: &Element, home: Home, from: &Url, base: &Url, devices: &mut Vec<Device>) {
    if devices.len() >= MOST_DEVICES {
        return;
    }
    if let Some(device) = media_server(element, home, from, base)
        && !devices.iter().any(|known: &Device| known.udn == device.udn)
    {
        devices.push(device);
    }
    for inside in element
        .all("deviceList")
        .flat_map(|list| list.all("device"))
    {
        gather(inside, home, from, base, devices);
    }
}

fn media_server(element: &Element, home: Home, from: &Url, base: &Url) -> Option<Device> {
    if !element.text_of("deviceType")?.starts_with(MEDIA_SERVER) {
        return None;
    }
    let udn = element.text_of("UDN").filter(|udn| is_udn(udn))?;
    let control = element
        .all("serviceList")
        .flat_map(|list| list.all("service"))
        .filter(|service| {
            service
                .text_of("serviceType")
                .is_some_and(|kind| kind.starts_with(CONTENT_DIRECTORY))
        })
        .find_map(|service| home.address(base, service.text_of("controlURL")?))?;
    let name = element
        .text_of("friendlyName")
        .map(|name| clean(name, MOST_NAME))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Media server".to_owned());
    Some(Device {
        udn: udn.to_owned(),
        name,
        description: from.clone(),
        control,
        home,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UDN: &str = "uuid:4d696e69-444c-164e-9d41-000000000001";

    fn from() -> Url {
        Url::parse("http://192.168.1.20:8200/rootDesc.xml").expect("an address")
    }

    /// A description in the shape MiniDLNA and the architecture give.
    fn description(inside_root: &str, device: &str) -> String {
        format!(
            r#"<?xml version="1.0"?>
            <root xmlns="urn:schemas-upnp-org:device-1-0">
              <specVersion><major>1</major><minor>0</minor></specVersion>
              {inside_root}
              <device>{device}</device>
            </root>"#
        )
    }

    fn server(name: &str, udn: &str, control: &str) -> String {
        format!(
            r#"<deviceType>urn:schemas-upnp-org:device:MediaServer:1</deviceType>
            <friendlyName>{name}</friendlyName>
            <manufacturer>Made up</manufacturer>
            <UDN>{udn}</UDN>
            <serviceList>
              <service>
                <serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType>
                <controlURL>/ctl/ConnectionMgr</controlURL>
              </service>
              <service>
                <serviceType>urn:schemas-upnp-org:service:ContentDirectory:1</serviceType>
                <serviceId>urn:upnp-org:serviceId:ContentDirectory</serviceId>
                <SCPDURL>/ContentDir.xml</SCPDURL>
                <controlURL>{control}</controlURL>
                <eventSubURL>/evt/ContentDir</eventSubURL>
              </service>
            </serviceList>"#
        )
    }

    fn one(text: &str) -> Option<Device> {
        let mut devices = read(text, &from());
        assert!(devices.len() <= 1, "{devices:?}");
        devices.pop()
    }

    #[test]
    fn a_media_server_is_read() {
        let device = one(&description(
            "",
            &server("  Attic \n shelf ", UDN, "/ctl/ContentDir"),
        ))
        .expect("a server");
        assert_eq!(device.udn, UDN);
        assert_eq!(device.name, "Attic shelf");
        assert_eq!(
            device.control.as_str(),
            "http://192.168.1.20:8200/ctl/ContentDir"
        );
        assert_eq!(device.description, from());
        // A later version of either is one too.
        let later = server("Attic", UDN, "/ctl")
            .replace("MediaServer:1", "MediaServer:4")
            .replace("ContentDirectory:1", "ContentDirectory:3");
        assert!(one(&description("", &later)).is_some());
        // A name that says nothing is replaced.
        let nameless = one(&description("", &server("\u{202E}\u{0}", UDN, "/ctl")));
        assert_eq!(nameless.expect("a server").name, "Media server");
    }

    #[test]
    fn the_control_address_stays_at_the_devices_own_number() {
        for (base, control, wanted) in [
            (
                "",
                "ctl/ContentDir",
                "http://192.168.1.20:8200/ctl/ContentDir",
            ),
            (
                "",
                "http://192.168.1.20:8200/ctl",
                "http://192.168.1.20:8200/ctl",
            ),
            // Another port of the same computer, by the address itself
            // or by the base.
            (
                "",
                "http://192.168.1.20:49152/ctl",
                "http://192.168.1.20:49152/ctl",
            ),
            (
                "<URLBase>http://192.168.1.20:49152/upnp/</URLBase>",
                "ctl",
                "http://192.168.1.20:49152/upnp/ctl",
            ),
            // A base somewhere else is no base.
            (
                "<URLBase>http://8.8.8.8/</URLBase>",
                "/ctl",
                "http://192.168.1.20:8200/ctl",
            ),
            (
                "<URLBase>http://192.168.1.99:8200/</URLBase>",
                "/ctl",
                "http://192.168.1.20:8200/ctl",
            ),
        ] {
            let device = one(&description(base, &server("Attic", UDN, control)));
            assert_eq!(
                device.as_ref().map(|device| device.control.as_str()),
                Some(wanted),
                "{base} {control}"
            );
        }
        for control in [
            "http://192.168.1.21:8200/ctl",
            "http://8.8.8.8/ctl",
            "http://music.example/ctl",
            "//music.example/ctl",
            "http://nas.local:8200/ctl",
            "ftp://192.168.1.20/ctl",
            "file:///etc/passwd",
            "",
        ] {
            assert_eq!(
                one(&description("", &server("Attic", UDN, control))),
                None,
                "{control}"
            );
        }
    }

    #[test]
    fn what_is_no_media_server_is_not_read() {
        let good = description("", &server("Attic", UDN, "/ctl"));
        for bad in [
            good.replace("MediaServer", "MediaRenderer"),
            good.replace("ContentDirectory:1", "RenderingControl:1"),
            good.replace(UDN, "uuid:a b\r\nST: ssdp:all"),
            good.replace(UDN, "4d696e69"),
            good.replace("<root ", "<html "),
            good.replace(
                "<?xml version=\"1.0\"?>",
                "<!DOCTYPE root [<!ENTITY x \"y\">]>",
            ),
            good.replace("Attic", "&attic;").replace(UDN, "&udn;"),
            String::new(),
            "{\"friendlyName\":\"Attic\"}".to_owned(),
        ] {
            assert!(read(&bad, &from()).is_empty(), "{bad}");
        }
        // And nothing is read of one fetched from where no server may be.
        let far = Url::parse("http://8.8.8.8/rootDesc.xml").expect("an address");
        assert!(read(&good, &far).is_empty());
    }

    #[test]
    fn a_media_server_inside_another_device_is_found() {
        let other = "uuid:4d696e69-444c-164e-9d41-000000000002";
        let inside = format!(
            "<deviceType>urn:schemas-upnp-org:device:Basic:1</deviceType>\
             <friendlyName>A box</friendlyName><UDN>uuid:box</UDN>\
             <deviceList><device>{}</device><device>{}</device><device>{}</device></deviceList>",
            server("Attic", UDN, "/ctl/1"),
            server("Cellar", other, "/ctl/2"),
            // The same one listed twice counts once.
            server("Attic again", UDN, "/ctl/3"),
        );
        let devices = read(&description("", &inside), &from());
        let names: Vec<_> = devices.iter().map(|device| device.name.as_str()).collect();
        assert_eq!(names, ["Attic", "Cellar"]);
    }

    #[test]
    fn no_more_servers_are_taken_from_one_description_than_the_limit() {
        let many: String = (0..MOST_DEVICES + 20)
            .map(|n| {
                let device = server(&format!("Box {n}"), &format!("uuid:box-{n}"), "/ctl");
                format!("<device>{device}</device>")
            })
            .collect();
        let inside = format!(
            "<deviceType>urn:schemas-upnp-org:device:Basic:1</deviceType>\
             <deviceList>{many}</deviceList>"
        );
        let devices = read(&description("", &inside), &from());
        assert_eq!(devices.len(), MOST_DEVICES);
        assert_eq!(devices[0].name, "Box 0");
    }

    #[test]
    fn devices_nested_without_end_are_given_up_on() {
        let mut inside = server("Deep", UDN, "/ctl");
        for _ in 0..200 {
            inside = format!(
                "<deviceType>urn:schemas-upnp-org:device:Basic:1</deviceType>\
                 <deviceList><device>{inside}</device></deviceList>"
            );
        }
        assert!(read(&description("", &inside), &from()).is_empty());
    }
}
