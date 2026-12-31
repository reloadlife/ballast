use super::*;

/// From GVfs 1.54 with a camera and an Android phone that were recorded.
const MOUNTS: &str = "\
Volume(0): Canon Digital Camera
  Type: GProxyVolume (GProxyVolumeMonitorGPhoto2)
  ids:
   unix-device: '/dev/bus/usb/001/015'
  activation_root=gphoto2://Canon_Inc._Canon_Digital_Camera_C767/
  themed icons:  [camera-photo]
  can_mount=1
  should_automount=1
  Mount(0): Canon Digital Camera -> gphoto2://Canon_Inc._Canon_Digital_Camera_C767/
    Type: GProxyShadowMount (GProxyVolumeMonitorGPhoto2)
    default_location=gphoto2://Canon_Inc._Canon_Digital_Camera_C767/
    is_shadowed=0
Volume(1): MiniPro
  Type: GProxyVolume (GProxyVolumeMonitorMTP)
  ids:
   unix-device: '/dev/bus/usb/001/024'
  activation_root=mtp://Sony_MiniPro_0123456789ABCDEF/
  can_mount=1
Drive(0): Disk
  ids:
   unix-device: '/dev/sda'
Mount(1): Canon Digital Camera -> gphoto2://Canon_Inc._Canon_Digital_Camera_C767/
  Type: GDaemonMount
  default_location=gphoto2://Canon_Inc._Canon_Digital_Camera_C767/
";

#[test]
fn reads_what_is_mounted() {
    let found = volumes(MOUNTS);
    let volume = |name: &str, device: &str, root: &str, is_mounted| Volume {
        name: name.into(),
        device: device.into(),
        root: root.into(),
        is_mounted,
    };
    assert_eq!(
        found,
        [
            volume(
                "Canon Digital Camera",
                "/dev/bus/usb/001/015",
                "gphoto2://Canon_Inc._Canon_Digital_Camera_C767/",
                true
            ),
            volume("MiniPro", "/dev/bus/usb/001/024", "mtp://Sony_MiniPro_0123456789ABCDEF/", false),
        ]
    );
    assert_eq!(top("gphoto2://Canon/store_00010001"), "gphoto2://Canon/");
    assert_eq!(top("mtp://[usb:001,024]/"), "mtp://[usb:001,024]/");
}

#[test]
fn reads_a_listing() {
    let text = "gphoto2://C/DCIM/101APPLE\t0\t(directory)\tstandard::content-type=inode/directory access::can-delete=TRUE\n\
        gphoto2://C/DCIM/IMG%200002%20%C3%A9.JPG\t90001\t(regular)\taccess::can-delete=TRUE time::modified=1798743918\n\
        mtp://C/Internal/DCIM/a%09b.jpg\t5\t(regular)\tid::file=mtp:host=C:12 access::can-delete=FALSE\n\
        something else\n";
    let found = entries(text);
    assert_eq!(found.len(), 3);
    assert!(found[0].is_folder && found[0].name == "101APPLE");
    let photo = &found[1];
    assert_eq!((photo.name.as_str(), photo.bytes, photo.date), ("IMG 0002 é.JPG", 90_001, Some(1_798_743_918)));
    assert!(photo.can_delete && photo.mark.is_none());
    assert_eq!((found[2].name.as_str(), found[2].mark.as_deref()), ("a\tb.jpg", Some("mtp:host=C:12")));
    assert!(!found[2].can_delete);
    assert_eq!(decoded("100%.jpg%F"), "100%.jpg%F");
}

#[test]
fn finds_the_reason_in_what_gio_prints() {
    let errors = "\n(process:1): GVFS-WARNING **: monitor says it's not supported\n\
        gio: gphoto2://[usb:001,015]/: Error initializing camera: -7: I/O problem\nLIBMTP PANIC\n";
    assert_eq!(complaint(errors), "Error initializing camera: -7: I/O problem");
}

#[test]
fn knows_phones_among_usb_devices() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("{text}\n")).unwrap();
    };
    let device = |name: &str, number: &str, vendor: &str, product: &str, class: [&str; 3], interface: &str| {
        for (file, text) in [("busnum", "1"), ("devnum", number), ("idVendor", vendor), ("product", product)] {
            write(&format!("{name}/{file}"), text);
        }
        for (file, text) in ["bInterfaceClass", "bInterfaceSubClass", "bInterfaceProtocol"].iter().zip(class) {
            write(&format!("{name}:1.0/{file}"), text);
        }
        if !interface.is_empty() {
            write(&format!("{name}:1.0/interface"), interface);
        }
    };
    device("1-1", "9", "05ac", "iPhone", ["06", "01", "01"], "PTP");
    device("1-2.4", "10", "18d1", "Pixel 9", ["ff", "ff", "00"], "MTP");
    device("1-3", "3", "046d", "Mouse", ["03", "01", "02"], "");
    let usb = |number, name: &str, is_apple, is_mtp| Usb { bus: 1, number, name: name.into(), is_apple, is_mtp };
    let found = plugged(dir.path().to_str().unwrap());
    assert_eq!(found, [usb(9, "iPhone", true, false), usb(10, "Pixel 9", false, true)]);
    assert!(plugged("/no/such/folder").is_empty());
}
