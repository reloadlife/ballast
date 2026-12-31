use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::Win32::Devices::PortableDevices::{
    IEnumPortableDeviceObjectIDs, IEnumPortableDeviceObjectIDs_Impl, IPortableDeviceContent_Impl,
    IPortableDeviceProperties_Impl, IPortableDeviceResources_Impl,
};
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, HGLOBAL, S_FALSE};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{CoTaskMemAlloc, IStream, STREAM_SEEK_SET};
use windows::core::{OutRef, Ref, implement};

use super::*;

/// "At least one wasn't deleted" is a success to COM, and never to Ballast.
#[test]
fn only_a_plain_yes_counts_as_deleted() {
    assert!(is_gone(S_OK).is_ok());
    assert!(is_gone(S_FALSE).is_err_and(|e| e.is_none()));
    assert!(is_gone(E_FAIL).is_err_and(|e| e.is_some()));
}

#[test]
fn drives_are_not_phones() {
    assert!(is_phone(r"\\?\usb#vid_18d1&pid_4ee1#8a2x0k5v#{6ac27878-a6fa-4155-ba85-f98f491d4f33}"));
    assert!(!is_phone(r"\\?\swd#wpdbusenum#_??_usbstor#disk&ven_sandisk#{6ac27878-a6fa-4155-ba85-f98f491d4f33}"));
    assert!(is_apple(r"\\?\USB#VID_05AC&PID_12A8&MI_00#6&1"));
}

#[test]
fn dates_come_as_local_days() {
    let mut value = PROPVARIANT::default();
    assert_eq!(unix(&value), None);
    // SAFETY: a number, with the kind that goes with it.
    unsafe {
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_DATE;
        // Noon on 2 January 2026.
        inner.Anonymous.date = 46_024.5;
    }
    let date = unix(&value).unwrap();
    assert_eq!(date + dates::local_offset(date), 1_767_355_200);
}

/// The real API with no phone there, which is all a test machine has.
#[test]
fn looks_for_phones() {
    match connected() {
        Ok(phones) => println!("{} phones", phones.len()),
        Err(error) => assert!(error.to_string().contains("Media Feature Pack"), "{error}"),
    }
}

/// A phone made of the API's own interfaces, so what crosses them is tried:
/// who frees which text, how a list ends, and what a "no" looks like.
#[derive(Default)]
struct Inside {
    /// Parent, id, name, contents. A folder has none.
    objects: Vec<(&'static str, &'static str, &'static str, Option<Vec<u8>>)>,
    refuses: Cell<HRESULT>,
    deleted: RefCell<Vec<String>>,
}

type Answer<T> = windows::core::Result<T>;

fn no<T>() -> Answer<T> {
    Err(E_NOTIMPL.into())
}

#[implement(IPortableDeviceContent)]
struct Content(Rc<Inside>);

impl IPortableDeviceContent_Impl for Content_Impl {
    fn EnumObjects(
        &self,
        _: u32,
        parent: &PCWSTR,
        _: Ref<IPortableDeviceValues>,
    ) -> Answer<IEnumPortableDeviceObjectIDs> {
        // SAFETY: a text that ends with a NUL, as everywhere here.
        let parent = unsafe { parent.to_string() }.unwrap();
        let ids = self.0.objects.iter().filter(|o| o.0 == parent).map(|o| o.1).collect();
        Ok(Ids(RefCell::new(ids)).into())
    }
    fn Properties(&self) -> Answer<IPortableDeviceProperties> {
        Ok(Properties(self.0.clone()).into())
    }
    fn Transfer(&self) -> Answer<IPortableDeviceResources> {
        Ok(Resources(self.0.clone()).into())
    }
    fn Delete(
        &self,
        options: u32,
        ids: Ref<IPortableDevicePropVariantCollection>,
        _: OutRef<IPortableDevicePropVariantCollection>,
    ) -> Answer<()> {
        assert_eq!(options, 0, "never what's inside a folder too");
        let ids = ids.ok()?;
        let (mut count, value) = (0, PROPVARIANT::default());
        // SAFETY: both are written to, whatever their types say.
        let id = unsafe {
            ids.GetCount(&raw mut count)?;
            ids.GetAt(0, &value)?;
            assert_eq!((count, value.Anonymous.Anonymous.vt), (1, VT_LPWSTR));
            value.Anonymous.Anonymous.Anonymous.pwszVal.to_string().unwrap()
        };
        if self.0.refuses.get() != S_OK {
            return Err(windows::core::Error::from_hresult(self.0.refuses.get()));
        }
        self.0.deleted.borrow_mut().push(id);
        Ok(())
    }
    fn CreateObjectWithPropertiesOnly(&self, _: Ref<IPortableDeviceValues>, _: *mut PWSTR) -> Answer<()> {
        no()
    }
    fn CreateObjectWithPropertiesAndData(
        &self,
        _: Ref<IPortableDeviceValues>,
        _: OutRef<IStream>,
        _: *mut u32,
        _: *mut PWSTR,
    ) -> Answer<()> {
        no()
    }
    fn GetObjectIDsFromPersistentUniqueIDs(
        &self,
        _: Ref<IPortableDevicePropVariantCollection>,
    ) -> Answer<IPortableDevicePropVariantCollection> {
        no()
    }
    fn Cancel(&self) -> Answer<()> {
        no()
    }
    fn Move(
        &self,
        _: Ref<IPortableDevicePropVariantCollection>,
        _: &PCWSTR,
        _: OutRef<IPortableDevicePropVariantCollection>,
    ) -> Answer<()> {
        no()
    }
    fn Copy(
        &self,
        _: Ref<IPortableDevicePropVariantCollection>,
        _: &PCWSTR,
        _: OutRef<IPortableDevicePropVariantCollection>,
    ) -> Answer<()> {
        no()
    }
}

#[implement(IEnumPortableDeviceObjectIDs)]
struct Ids(RefCell<Vec<&'static str>>);

impl IEnumPortableDeviceObjectIDs_Impl for Ids_Impl {
    fn Next(&self, room: u32, ids: *mut PWSTR, count: *mut u32) -> HRESULT {
        let mut left = self.0.borrow_mut();
        // Few at a time, and a part of what was asked for is S_FALSE.
        let given: Vec<_> = (0..room.min(2)).map_while(|_| (!left.is_empty()).then(|| left.remove(0))).collect();
        // SAFETY: there's room for `room` texts, each its receiver's to free.
        unsafe {
            for (at, id) in given.iter().enumerate() {
                let text = wide(id);
                let copy = CoTaskMemAlloc(text.len() * 2).cast::<u16>();
                copy.copy_from_nonoverlapping(text.as_ptr(), text.len());
                *ids.add(at) = PWSTR(copy);
            }
            *count = given.len() as u32;
        }
        S_FALSE
    }
    fn Skip(&self, _: u32) -> HRESULT {
        E_NOTIMPL
    }
    fn Reset(&self) -> Answer<()> {
        no()
    }
    fn Clone(&self) -> Answer<IEnumPortableDeviceObjectIDs> {
        no()
    }
    fn Cancel(&self) -> Answer<()> {
        no()
    }
}

#[implement(IPortableDeviceProperties)]
struct Properties(Rc<Inside>);

impl IPortableDeviceProperties_Impl for Properties_Impl {
    fn GetValues(&self, id: &PCWSTR, keys: Ref<IPortableDeviceKeyCollection>) -> Answer<IPortableDeviceValues> {
        let mut count = 0;
        // SAFETY: texts end with a NUL and are copied.
        unsafe {
            keys.ok()?.GetCount(&raw mut count)?;
            assert_eq!(count as usize, KEYS.len());
            let id = id.to_string().unwrap();
            if self.0.deleted.borrow().contains(&id) {
                return Err(E_FAIL.into());
            }
            let (parent, _, name, contents) = self.0.objects.iter().find(|o| o.1 == id).unwrap();
            let values: IPortableDeviceValues = CoCreateInstance(&PortableDeviceValues, None, CLSCTX_INPROC_SERVER)?;
            let name = wide(name);
            values.SetStringValue(&WPD_OBJECT_NAME, PCWSTR(name.as_ptr()))?;
            values.SetBoolValue(&WPD_OBJECT_CAN_DELETE, true)?;
            if let Some(contents) = contents {
                values.SetUnsignedLargeIntegerValue(&WPD_OBJECT_SIZE, contents.len() as u64)?;
            } else if *parent == DEVICE {
                values.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, &WPD_CONTENT_TYPE_FUNCTIONAL_OBJECT)?;
                if id != "dialer" {
                    values.SetGuidValue(&WPD_FUNCTIONAL_OBJECT_CATEGORY, &WPD_FUNCTIONAL_CATEGORY_STORAGE)?;
                }
            } else {
                values.SetGuidValue(&WPD_OBJECT_CONTENT_TYPE, &WPD_CONTENT_TYPE_FOLDER)?;
            }
            Ok(values)
        }
    }
    fn GetSupportedProperties(&self, _: &PCWSTR) -> Answer<IPortableDeviceKeyCollection> {
        no()
    }
    fn GetPropertyAttributes(&self, _: &PCWSTR, _: *const PROPERTYKEY) -> Answer<IPortableDeviceValues> {
        no()
    }
    fn SetValues(&self, _: &PCWSTR, _: Ref<IPortableDeviceValues>) -> Answer<IPortableDeviceValues> {
        no()
    }
    fn Delete(&self, _: &PCWSTR, _: Ref<IPortableDeviceKeyCollection>) -> Answer<()> {
        no()
    }
    fn Cancel(&self) -> Answer<()> {
        no()
    }
}

#[implement(IPortableDeviceResources)]
struct Resources(Rc<Inside>);

impl IPortableDeviceResources_Impl for Resources_Impl {
    fn GetStream(
        &self,
        id: &PCWSTR,
        _: *const PROPERTYKEY,
        mode: u32,
        best: *mut u32,
        stream: OutRef<IStream>,
    ) -> Answer<()> {
        assert_eq!(mode, STGM_READ.0);
        // SAFETY: a stream over memory of its own, given its bytes at once.
        unsafe {
            *best = 1000;
            let id = id.to_string().unwrap();
            let contents = self.0.objects.iter().find(|o| o.1 == id).and_then(|o| o.3.clone()).unwrap();
            let made = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
            made.Write(contents.as_ptr().cast(), contents.len() as u32, None).ok()?;
            made.Seek(0, STREAM_SEEK_SET, None)?;
            stream.write(Some(made))
        }
    }
    fn GetSupportedResources(&self, _: &PCWSTR) -> Answer<IPortableDeviceKeyCollection> {
        no()
    }
    fn GetResourceAttributes(&self, _: &PCWSTR, _: *const PROPERTYKEY) -> Answer<IPortableDeviceValues> {
        no()
    }
    fn Delete(&self, _: &PCWSTR, _: Ref<IPortableDeviceKeyCollection>) -> Answer<()> {
        no()
    }
    fn Cancel(&self) -> Answer<()> {
        no()
    }
    fn CreateResource(
        &self,
        _: Ref<IPortableDeviceValues>,
        _: OutRef<IStream>,
        _: *mut u32,
        _: *mut PWSTR,
    ) -> Answer<()> {
        no()
    }
}

#[test]
fn lists_copies_and_deletes_through_the_real_interfaces() {
    let com = Com::new();
    let photo: Vec<u8> = (0..200_000u32).map(|n| n as u8).collect();
    let inside = Rc::new(Inside {
        objects: vec![
            (DEVICE, "s1", "Internal storage", None),
            (DEVICE, "dialer", "Phone", None),
            ("s1", "o1", "DCIM", None),
            ("s1", "o2", "Android", None),
            ("o1", "o3", "one.jpg", Some(photo.clone())),
            ("o1", "o4", "two.jpg", Some(photo.clone())),
            ("o1", "o5", "three.mp4", Some(photo.clone())),
        ],
        ..Inside::default()
    });
    let content: IPortableDeviceContent = Content(inside.clone()).into();
    // SAFETY: plain questions of the objects above.
    let (properties, resources) = unsafe { (content.Properties().unwrap(), content.Transfer().unwrap()) };
    let open = Open { content, properties, resources, keys: keys().unwrap(), can_write: true };
    let mut phone = Phone { name: "Pixel".into(), device: String::new(), open: Some(open), _com: com };

    let stop = CancelFlag::new();
    let top = phone.list(DEVICE, &stop).unwrap();
    assert_eq!(top.iter().map(|e| (e.name.as_str(), e.is_folder)).collect::<Vec<_>>(), [("Internal storage", true)]);
    let photos = phone.list("o1", &stop).unwrap();
    assert_eq!(photos.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["o3", "o4", "o5"]);
    assert_eq!((photos[0].bytes, photos[0].can_delete, photos[0].is_folder), (200_000, true, false));
    assert_eq!(phone.look(&photos[0]).unwrap(), photos[0]);

    let dir = tempfile::tempdir().unwrap();
    let to = paths::join(&paths::from_native(dir.path()).unwrap(), "copy");
    phone.fetch(&photos[0], &to, &stop).unwrap();
    assert_eq!(std::fs::read(paths::native(&to)).unwrap(), photo);

    for refusal in [S_FALSE, E_FAIL] {
        inside.refuses.set(refusal);
        assert!(phone.remove(&photos[1]).is_err(), "{refusal:?}");
    }
    assert!(inside.deleted.borrow().is_empty());
    inside.refuses.set(S_OK);
    phone.remove(&photos[1]).unwrap();
    assert_eq!(*inside.deleted.borrow(), ["o4"]);
    assert!(phone.look(&photos[1]).is_err());
}
