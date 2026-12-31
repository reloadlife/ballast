//! Restore points and shadow copies. Windows shows them to administrators
//! alone, so nobody else's process even asks. One run of PowerShell reads
//! everything there is.

use serde::Deserialize;

use super::*;

/// The classes themselves: `vssadmin` translates what it says. Dates and
/// drives are spelled out, since both come as objects. Thailand's calendar,
/// for one, would have another year.
const READ: &str = "$ErrorActionPreference = 'Stop'; \
$drives = @{}; Get-CimInstance Win32_Volume | ForEach-Object { $drives[$_.DeviceID] = $_.Name }; \
$copies = @(Get-CimInstance Win32_ShadowCopy | ForEach-Object { @{ id = $_.ID; drive = $drives[$_.VolumeName]; \
taken = $_.InstallDate.ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ', [cultureinfo]::InvariantCulture); visible = [bool]$_.ClientAccessible; \
plain = [bool]$_.NoWriters; exposed = [bool]($_.ExposedName -or $_.ExposedPath); state = [int]$_.State } }); \
$space = @(Get-CimInstance Win32_ShadowStorage | ForEach-Object { @{ drive = $drives[$_.Volume.DeviceID]; \
used = [double]$_.UsedSpace; most = [double]$_.MaxSpace } }); \
$points = $null; $problem = $null; \
try { $points = @(Get-CimInstance -Namespace root/default -ClassName SystemRestore | ForEach-Object { \
@{ number = [int64]$_.SequenceNumber; taken = [string]$_.CreationTime; note = [string]$_.Description; kind = [int]$_.RestorePointType } }) } \
catch { if ($_.Exception.NativeErrorCode -ne 'InvalidClass') { $problem = $_.Exception.Message } }; \
[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
@{ copies = $copies; space = $space; points = $points; problem = $problem } | ConvertTo-Json -Depth 4 -Compress";

/// A restore point's shadow copy is made at the same time, give or take.
const TOGETHER: i64 = 180;
/// `VSS_SS_CREATED`: finished, and not being used to make a backup.
const CREATED: i64 = 12;

#[derive(Deserialize)]
struct Answer {
    copies: Vec<Copy>,
    space: Vec<Storage>,
    /// None where Windows has no System Restore, as on Server.
    points: Option<Vec<Point>>,
    problem: Option<String>,
}

#[derive(Deserialize)]
struct Copy {
    id: String,
    drive: Option<String>,
    taken: String,
    /// Made to stay, for people to look into, rather than for a backup.
    visible: bool,
    /// Made without telling programs, as `vssadmin` and Previous Versions do.
    plain: bool,
    exposed: bool,
    state: i64,
}

#[derive(Deserialize)]
struct Storage {
    drive: Option<String>,
    used: f64,
    most: f64,
}

#[derive(Deserialize)]
struct Point {
    number: i64,
    taken: String,
    note: String,
    kind: i64,
}

impl Host {
    pub(super) fn windows(&self) -> Survey {
        let mut survey = Survey::default();
        if !self.is_administrator {
            let why = "Windows shows these only to an administrator. In a terminal opened as one, this does.";
            for (tool, command) in [
                (Tool::ShadowCopies, "vssadmin list shadowstorage"),
                (Tool::SystemRestore, "powershell Get-ComputerRestorePoint"),
            ] {
                survey.unread.push(Unread { tool, why: why.into(), command: Some(command.into()) });
            }
            return survey;
        }
        let arguments = ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", READ];
        let answer = self.run("powershell", &arguments, Duration::from_secs(60)).map_err(|e| e.to_string());
        let answer = answer.and_then(|o| if o.succeeded() { Ok(o) } else { Err(reason(&o)) });
        match answer.and_then(|o| {
            read(&o.text(), paths::volume_root().trim_end_matches('/'))
                .ok_or("Windows' answer couldn't be understood.".into())
        }) {
            Ok(found) => found,
            Err(why) => {
                for tool in [Tool::ShadowCopies, Tool::SystemRestore] {
                    survey.unread.push(Unread { tool, why: why.clone(), command: None });
                }
                survey
            }
        }
    }
}

/// "C:\" as "C:"; the volume's folder where it has no letter.
fn drive(name: Option<&String>) -> String {
    name.map_or("a drive without a letter".into(), |n| n.trim_end_matches('\\').to_owned())
}

fn is_guid(id: &str) -> bool {
    let inner = id.strip_prefix('{').and_then(|i| i.strip_suffix('}')).unwrap_or("");
    inner.len() == 36 && inner.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// `startup` is the drive Windows is on, "C:".
pub(super) fn read(text: &str, startup: &str) -> Option<Survey> {
    let answer: Answer = serde_json::from_str(text.trim().trim_start_matches('\u{feff}')).ok()?;
    let mut survey = Survey::default();
    for point in answer.points.iter().flatten() {
        let number = u32::try_from(point.number).ok()?;
        let taken = point_date(&point.taken);
        let key = Key::RestorePoint(number);
        let id = format!("restore-point:{number}");
        let mut snapshot = Snapshot::new(id, Tool::SystemRestore, startup, &number.to_string(), taken, key);
        let kind = match point.kind {
            0 => "before an installation",
            1 => "before an app was removed",
            7 => "made by Windows on schedule",
            10 => "before a driver was installed",
            12 => "before settings changed",
            13 => "of an operation that was cancelled",
            16 => "made by hand",
            17 | 18 => "before a Windows update",
            _ => "",
        };
        let note = [point.note.trim(), kind].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>();
        snapshot.note = note.join(", ");
        survey.snapshots.push(snapshot);
    }
    for copy in &answer.copies {
        let taken = dates::from_iso(&copy.taken);
        let place = drive(copy.drive.as_ref());
        let apart = |p: &Snapshot| p.taken.zip(taken).map_or(i64::MAX, |(p, t)| (p - t).abs());
        let points = survey.snapshots.iter_mut().filter(|p| p.tool == Tool::SystemRestore);
        let point = points.min_by_key(|p| apart(p)).filter(|p| copy.visible && !copy.plain && apart(p) <= TOGETHER);
        let is_busy = copy.exposed || copy.state != CREATED;
        let busy = "A program is using it.";
        let mut made_with = None;
        if let Some(point) = point {
            if is_busy {
                point.keep(busy);
            }
            // The restore point stands for its shadow copy. Those of other
            // drives are made with it, and Windows doesn't say if they stay.
            if place == startup {
                continue;
            }
            if !point.along.contains(&place) {
                point.along.push(place.clone());
            }
            made_with = Some(format!("It was made with {}, and may go with it.", point.id));
        }
        let is_known = copy.visible && copy.plain && copy.drive.is_some() && is_guid(&copy.id);
        let (tool, key) =
            if is_known { (Tool::ShadowCopies, Key::Shadow(copy.id.clone())) } else { (Tool::Unknown, Key::Unknown) };
        let mut snapshot = Snapshot::new(format!("shadow:{}", copy.id), tool, &place, &copy.id, taken, key);
        if is_busy {
            snapshot.keep(busy);
        }
        snapshot.kept = snapshot.kept.or(made_with);
        survey.snapshots.push(snapshot);
    }
    for storage in &answer.space {
        let place = drive(storage.drive.as_ref());
        survey.space.push(Space {
            bytes: Some(storage.used as i64),
            at_least: false,
            // Without a limit it's the largest number there is.
            limit: Some(storage.most).filter(|m| *m > 0.0 && *m < 9e18).map(|m| m as i64),
            note: Some("Windows makes room by itself, oldest first, once they reach the limit.".into()),
            on_startup_disk: place == startup,
            place,
        });
    }
    if let Some(why) = answer.problem {
        survey.unread.push(Unread { tool: Tool::SystemRestore, why, command: None });
    }
    sort_space(&mut survey.space);
    Some(survey)
}

/// "20261231190132.123456-000", in UTC.
fn point_date(text: &str) -> Option<i64> {
    let part = |range: std::ops::Range<usize>| text.get(range);
    let iso = format!(
        "{}-{}-{}T{}:{}:{}Z",
        part(0..4)?,
        part(4..6)?,
        part(6..8)?,
        part(8..10)?,
        part(10..12)?,
        part(12..14)?
    );
    dates::from_iso(&iso)
}

/// Through System Restore's own library. It's looked up when it's needed:
/// Windows Server hasn't got it.
#[cfg(windows)]
pub(super) fn remove_restore_point(number: u32) -> Result<()> {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    let name: Vec<u16> = "srclient.dll\0".encode_utf16().collect();
    // SAFETY: both names end in a zero. The function takes a number and
    // returns one, and the library stays loaded while it runs.
    let code = unsafe {
        let library = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() {
            return Err(Error::other("This Windows has no System Restore."));
        }
        let code = GetProcAddress(library, c"SRRemoveRestorePoint".as_ptr().cast()).map(|function| {
            let remove: unsafe extern "system" fn(u32) -> u32 = std::mem::transmute(function);
            remove(number)
        });
        FreeLibrary(library);
        code
    };
    match code {
        Some(0) => Ok(()),
        Some(code) => {
            let why = std::io::Error::from_raw_os_error(code as i32);
            Err(Error::other(format!("System Restore couldn't remove restore point {number}: {why}")))
        }
        None => Err(Error::other("This Windows has no System Restore.")),
    }
}

#[cfg(not(windows))]
pub(super) fn remove_restore_point(_: u32) -> Result<()> {
    Err(Error::other("Only Windows has restore points."))
}

#[cfg(all(test, windows))]
mod real {
    use super::*;

    /// With made-up answers from Windows, in a region with its own calendar.
    #[test]
    fn dates_are_read_the_same_everywhere() {
        let made_up = r"[Threading.Thread]::CurrentThread.CurrentCulture = 'th-TH';
            function Get-CimInstance($ClassName, $Namespace) { switch ($ClassName) {
                Win32_Volume { [pscustomobject]@{ DeviceID = 'v'; Name = 'C:\' } }
                Win32_ShadowCopy { [pscustomobject]@{ ID = '{1}'; VolumeName = 'v'; State = 12; ClientAccessible = $true
                    InstallDate = [datetime]::new(2026, 12, 1, 10, 0, 20, [DateTimeKind]::Utc) } }
            } };";
        let script = format!("{made_up} {READ}");
        let output = Host::current().run("powershell", &["-NoProfile", "-Command", &script], Duration::from_secs(60));
        let output = output.unwrap();
        let found = read(&output.text(), "C:").unwrap_or_else(|| panic!("{} {}", output.text(), output.errors()));
        assert_eq!(found.snapshots[0].taken.map(dates::to_iso).unwrap(), "2026-12-01T10:00:20Z");
    }

    /// Makes two shadow copies of the drive Windows is on and removes them,
    /// as an administrator, so only on a machine that's thrown away.
    #[test]
    #[ignore = "makes and removes real shadow copies"]
    fn _real_shadow_copies() {
        let host = Host::current();
        let create = "$ErrorActionPreference = 'Stop'; \
            $made = Invoke-CimMethod -ClassName Win32_ShadowCopy -MethodName Create \
            -Arguments @{ Volume = $env:SystemDrive + '\\'; Context = 'ClientAccessible' }; \
            if ($made.ReturnValue) { throw $made.ReturnValue }; $made.ShadowID";
        let made: Vec<String> = (0..2)
            .map(|_| {
                let output =
                    host.run("powershell", &["-NoProfile", "-Command", create], Duration::from_secs(120)).unwrap();
                assert!(output.succeeded(), "{}", output.errors());
                // The date only has seconds.
                std::thread::sleep(Duration::from_secs(2));
                format!("shadow:{}", output.text().trim())
            })
            .collect();
        let start = std::time::Instant::now();
        let survey = host.survey(&Tool::ALL);
        println!("One look takes {:?}: {survey:#?}", start.elapsed());
        let find = |id: &str| survey.snapshots.iter().find(|s| s.id.eq_ignore_ascii_case(id)).unwrap();
        assert_eq!(find(&made[0]).tool, Tool::ShadowCopies);
        assert!(find(&made[0]).can_remove() && find(&made[1]).kept.as_ref().unwrap().contains("newest"));
        assert!(!survey.space.is_empty() && survey.unread.is_empty());
        let steps = plan(&survey, &[find(&made[0]).id.clone()]).unwrap();
        let done = host.remove(&steps, |_, _| {}, || false).unwrap();
        println!("{done:?}");
        assert_eq!((done.gone.len(), done.problem), (1, None));
        // What Ballast never would: the last one.
        host.remove_step(&Step { tool: Tool::ShadowCopies, snapshots: vec![find(&made[1]).clone()] }).unwrap();
        assert!(host.survey(&Tool::ALL).snapshots.is_empty());
        // One that isn't there is an error, not a success.
        assert!(host.remove_step(&steps[0]).is_err());
    }
}
