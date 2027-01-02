//! A phone on a cable: the thread that holds it, what's ticked, and what a
//! copy or a deletion says.

use std::collections::HashSet;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use ballast_core::phone::{self, CablePhone, Groups, Item, Outcome, Reading};
use ballast_core::sync::CancelFlag;
use ballast_core::text::plain;
use ballast_core::{Error, Result, dates, format, paths, platform};

use super::cleanup::Tick;
use super::text::{self, plural};

pub const NOTE: &str =
    "Photos and videos on a phone or camera connected by cable. It's let go when you leave this page.";
pub const LOOKING: &str = "Looking for a phone…";
pub const NONE: &str = "No phone is connected";
pub const NONE_NOTE: &str = "Connect a phone or camera by cable and unlock it. An Android phone shows once its USB mode is File transfer or PTP.";
pub const LIST: &str = "List Photos and Videos";
pub const LIST_NOTE: &str = "Unlock it first. A full phone can take minutes. Nothing on it changes.";
pub const EMPTY: &str = "There are no photos or videos on it.";
pub const ICLOUD: &str = "It uses iCloud Photos: what's deleted here goes everywhere.";
pub const FOLDER: &str = "Folder to copy to";
pub const NO_DIALOG: &str = "This desktop has no folder dialog. Type or paste the folder instead.";
pub const MOVE: &str = "Copy, Then Delete…";
pub const MOVE_HINT: &str = "Deletes each one from the phone once its copy is complete";
/// Typed out before anything is deleted.
pub const WORD: &str = "delete";
/// Why a yes did nothing.
pub const NOT_LISTED: &str = "Nothing was changed: the phone has to be listed again first.";
pub const BUSY: &str = "Nothing was changed: something else is under way. Try again when it's done.";

type Task<D> = Box<dyn FnOnce(&mut Vec<D>) + Send>;

/// Phones stay on the thread they were found on, so they have one of their
/// own. It ends, and lets them go, when the last of these is dropped.
pub struct Cable<D> {
    tasks: Sender<Task<D>>,
}

impl<D> Clone for Cable<D> {
    fn clone(&self) -> Self {
        Self { tasks: self.tasks.clone() }
    }
}

enum News<P, T> {
    Progress(P),
    Done(Result<T>),
}

impl<D: 'static> Cable<D> {
    pub fn start() -> Self {
        let (tasks, waiting) = channel::<Task<D>>();
        // Without a thread nobody listens, and `ask` says so.
        let _ = std::thread::Builder::new().name("ballast-phone".into()).spawn(move || {
            let mut phones = Vec::new();
            waiting.into_iter().for_each(|task| task(&mut phones));
        });
        Self { tasks }
    }

    /// Runs `task` over there and waits for it: not for the UI thread.
    pub fn ask<P: Send + 'static, T: Send + 'static>(
        &self,
        task: impl FnOnce(&mut Vec<D>, &dyn Fn(P)) -> Result<T> + Send + 'static,
        progress: impl Fn(P),
    ) -> Result<T> {
        let (sender, news) = channel();
        let task = move |phones: &mut Vec<D>| {
            let report = |step| {
                let _ = sender.send(News::Progress(step));
            };
            let result = task(phones, &report);
            let _ = sender.send(News::Done(result));
        };
        let _ = self.tasks.send(Box::new(task));
        for step in news {
            match step {
                News::Progress(step) => progress(step),
                News::Done(result) => return result,
            }
        }
        Err(Error::other("The connection to the phone was lost. Look for it again."))
    }
}

/// What the page shows of a phone.
#[derive(Debug, Clone, PartialEq)]
pub struct Phone {
    pub name: String,
    pub why_not_delete: Option<String>,
    pub uses_icloud_photos: bool,
}

impl Phone {
    fn of(phone: &CablePhone) -> Self {
        Self {
            name: plain(&phone.name()),
            why_not_delete: phone.why_not_delete().map(|why| plain(&why)),
            uses_icloud_photos: phone.uses_icloud_photos() == Some(true),
        }
    }
}

pub enum Step {
    Reading(Reading),
    /// The item being copied, from 0.
    Copying(usize),
}

/// macOS waits this long for a phone to be unlocked; elsewhere it's an error.
const PATIENCE: Duration = Duration::from_secs(90);

pub fn connected(cable: &Cable<CablePhone>) -> Result<Vec<Phone>> {
    let look = |phones: &mut Vec<CablePhone>, _: &dyn Fn(())| {
        // Only one can hold a phone: these go first.
        phones.clear();
        *phones = phone::connected()?;
        Ok(phones.iter().map(Phone::of).collect())
    };
    cable.ask(look, |()| {})
}

fn at(phones: &mut [CablePhone], index: usize) -> Result<&mut CablePhone> {
    phones.get_mut(index).ok_or_else(|| Error::other("That phone isn't connected any more. Look for it again."))
}

/// Everything on it. Whether it lets go of anything is only known after.
pub fn read(
    cable: &Cable<CablePhone>,
    index: usize,
    stop: CancelFlag,
    progress: impl Fn(Step),
) -> Result<(Phone, Vec<Item>)> {
    let read = move |phones: &mut Vec<CablePhone>, report: &dyn Fn(Step)| {
        let phone = at(phones, index)?;
        let items = phone.read(PATIENCE, &stop, |r| report(Step::Reading(r)))?;
        Ok((Phone::of(phone), items))
    };
    cable.ask(read, progress)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Errand {
    Copy(String),
    CopyThenDelete(String),
    Delete,
}

impl Errand {
    /// What's being done, while it is.
    pub fn title(&self, phone: &Phone) -> String {
        let what = if *self == Self::Delete { "Deleting" } else { "Copying" };
        format!("{what} from {}", phone.name)
    }

    /// What's asked before anything is deleted, what it means, and what the
    /// button that says yes is called. Copying only adds files: None.
    pub fn question(&self, items: &[Item], phone: &Phone) -> Option<(String, Vec<String>, String)> {
        let (all, name) = (described(items.len(), items.iter().map(|i| i.bytes).sum()), &phone.name);
        let (title, how, confirm) = match self {
            Self::Copy(_) => return None,
            Self::CopyThenDelete(folder) => (
                format!("Copy {all} to {}, then delete them from {name}?", text::path(folder)),
                "Each one is deleted from the phone for good once its copy is complete.",
                "Copy and Delete",
            ),
            Self::Delete => (
                format!("Delete {all} from {name}?"),
                "They're deleted from the phone for good. Nothing is copied first.",
                "Delete from Phone",
            ),
        };
        let lasting = "They don't go to the Trash and aren't in Ballast's History, so nothing can put them back.";
        Some((title, vec![how.into(), lasting.into()], confirm.into()))
    }
}

/// How an errand went.
pub struct Done {
    pub outcome: Outcome,
    /// Before it was done, not while the phone was read again after.
    pub was_stopped: bool,
    /// What's on the phone now: nothing when that didn't change, an error
    /// when it has to be read again.
    pub left: Option<Result<Vec<Item>>>,
}

pub fn run(
    cable: &Cable<CablePhone>,
    index: usize,
    items: Vec<Item>,
    errand: Errand,
    stop: CancelFlag,
    progress: impl Fn(Step),
) -> Result<Done> {
    platform::check_account()?;
    if let Errand::Copy(folder) | Errand::CopyThenDelete(folder) = &errand {
        if !paths::native(folder).is_dir() {
            return Err(Error::other(format!("There's no folder at {}.", text::path(folder))));
        }
        phone::check_room(&items, folder)?;
    }
    let run = move |phones: &mut Vec<CablePhone>, report: &dyn Fn(Step)| {
        let phone = at(phones, index)?;
        phone.stop_with(&stop);
        let copying = |index| report(Step::Copying(index));
        let outcome = match &errand {
            Errand::Copy(folder) => phone::transfer(&items, phone, folder, false, &stop, copying),
            Errand::CopyThenDelete(folder) => phone::transfer(&items, phone, folder, true, &stop, copying),
            Errand::Delete => phone::delete(&items, phone),
        };
        let was_stopped = stop.is_set();
        let left = phone.is_outdated().then(|| phone.read(PATIENCE, &stop, |r| report(Step::Reading(r))));
        Ok(Done { outcome, was_stopped, left })
    };
    cable.ask(run, progress)
}

/// What to show for a step: a line, and how far along it is.
pub fn told(step: &Step, count: usize) -> (String, Option<f32>) {
    match step {
        Step::Reading(Reading::Locked) => ("Unlock the phone, and tap Trust if it asks".into(), None),
        Step::Reading(Reading::Percent(percent)) => (format!("Read {percent}%"), Some(*percent as f32 / 100.)),
        Step::Copying(index) => {
            (format!("Copying {} of {count}", index + 1), Some(*index as f32 / count.max(1) as f32))
        }
    }
}

/// How it went. The error is for when something stayed that shouldn't have,
/// or may have gone, also when it was stopped then.
pub fn outcome(outcome: &Outcome, was_stopped: bool) -> std::result::Result<String, String> {
    let mut lines = Vec::new();
    lines.extend((outcome.copied > 0).then(|| format!("Copied {}.", plural(outcome.copied, "item"))));
    lines.extend((outcome.deleted > 0).then(|| {
        let (count, freed) = (plural(outcome.deleted, "item"), format::bytes(outcome.freed));
        format!("Deleted {count} from the phone, {freed} freed there.")
    }));
    let is_well = outcome.unknown == 0 && outcome.problem.is_none();
    if was_stopped && is_well && lines.is_empty() {
        return Ok("Stopped before anything was done.".into());
    }
    lines.extend((outcome.kept > 0).then(|| format!("{} stayed on the phone.", plural(outcome.kept, "item"))));
    lines.extend(
        (outcome.unknown > 0).then(|| format!("{} may be gone from it or not.", plural(outcome.unknown, "item"))),
    );
    let is_all = outcome.kept == 0 && outcome.unknown == 0;
    lines.extend((was_stopped && !is_all).then(|| "Then it was stopped.".into()));
    lines.extend(outcome.problem.as_deref().map(plain));
    let text = lines.join(" ");
    if is_all || (was_stopped && is_well) { Ok(text) } else { Err(text) }
}

pub struct Pile {
    pub title: &'static str,
    pub note: &'static str,
    pub items: Vec<Item>,
    pub is_open: bool,
}

impl Pile {
    pub fn bytes(&self) -> i64 {
        self.items.iter().map(|i| i.bytes).sum()
    }
}

/// What's on a phone, in its groups, and what's ticked. Nothing is at first.
pub struct Photos {
    pub piles: Vec<Pile>,
    ticked: HashSet<String>,
}

/// A line on the page: a group, or an item of one that's open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Row {
    Pile(usize),
    Item(usize, usize),
}

impl Photos {
    pub fn new(items: Vec<Item>) -> Self {
        let groups = Groups::new(items);
        let pile = |title, note, items| Pile { title, note, items, is_open: false };
        let mut piles = vec![
            pile("Large videos", "100 MB or more, biggest first", groups.videos),
            pile("Screenshots", "Oldest first", groups.screenshots),
            pile("Burst frames", "Besides the ones the phone shows", groups.burst_extras),
            pile("Other photos and videos", "Biggest first", groups.others),
        ];
        piles.retain(|p| !p.items.is_empty());
        Self { piles, ticked: HashSet::new() }
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (at, pile) in self.piles.iter().enumerate() {
            rows.push(Row::Pile(at));
            rows.extend((0..pile.items.len()).filter(|_| pile.is_open).map(|item| Row::Item(at, item)));
        }
        rows
    }

    pub fn is_ticked(&self, item: &Item) -> bool {
        self.ticked.contains(&item.id)
    }

    pub fn tick(&self, pile: usize) -> Tick {
        let items = &self.piles[pile].items;
        match items.iter().filter(|i| self.is_ticked(i)).count() {
            0 => Tick::Off,
            n if n == items.len() => Tick::On,
            _ => Tick::Some,
        }
    }

    pub fn turn(&mut self, row: Row, on: bool) {
        let items = match row {
            Row::Pile(pile) => &self.piles[pile].items[..],
            Row::Item(pile, item) => std::slice::from_ref(&self.piles[pile].items[item]),
        };
        for item in items {
            if on {
                self.ticked.insert(item.id.clone());
            } else {
                self.ticked.remove(&item.id);
            }
        }
    }

    pub fn chosen(&self) -> Vec<Item> {
        self.piles.iter().flat_map(|p| &p.items).filter(|i| self.is_ticked(i)).cloned().collect()
    }

    /// The same without making a list of it.
    pub fn sum(&self) -> (usize, i64) {
        let chosen = self.piles.iter().flat_map(|p| &p.items).filter(|i| self.is_ticked(i));
        chosen.fold((0, 0), |(count, bytes), item| (count + 1, bytes + item.bytes))
    }
}

/// Everything that would be deleted, for the question.
pub fn listed(items: &[Item]) -> Vec<[String; 2]> {
    items.iter().map(|item| [plain(&item.name), facts(item)]).collect()
}

/// What's ticked.
pub fn summary((count, bytes): (usize, i64)) -> String {
    if count == 0 { "Nothing ticked".into() } else { described(count, bytes) }
}

pub fn reading(phone: &Phone) -> String {
    format!("Reading {}", phone.name)
}

/// The folder that was typed. None for one that depends on where a program
/// was started: nobody could say what that is.
pub fn folder(typed: &str) -> Option<String> {
    Some(text::typed_folder(typed)).filter(|folder| std::path::Path::new(folder).is_absolute())
}

pub fn day(item: &Item) -> String {
    item.date.map_or("no date".into(), dates::day)
}

pub fn described(count: usize, bytes: i64) -> String {
    format!("{} ({})", plural(count, "item"), format::bytes(bytes))
}

/// "12 MB · Dec 3, 2026"
pub fn facts(item: &Item) -> String {
    format!("{} · {}", day(item), format::bytes(item.bytes))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    fn item(id: &str, bytes: i64) -> Item {
        Item { id: id.into(), name: format!("{id}.jpg"), bytes, ..Item::default() }
    }

    /// Something that can't leave its thread, as a phone can't.
    struct Held(Rc<Cell<usize>>, Sender<usize>);

    impl Drop for Held {
        fn drop(&mut self) {
            let _ = self.1.send(self.0.get());
        }
    }

    #[test]
    fn one_thread_holds_a_phone_until_the_page_is_left() {
        let (sender, dropped) = channel();
        let cable = Cable::<Held>::start();
        let plug = move |phones: &mut Vec<Held>, report: &dyn Fn(usize)| {
            phones.push(Held(Rc::default(), sender));
            report(1);
            report(2);
            Ok(std::thread::current().id())
        };
        let steps = Cell::new(0);
        let there = cable.ask(plug, |step| steps.set(steps.get() + step)).unwrap();
        assert_eq!(steps.get(), 3);
        let again = cable.clone();
        let count = |phones: &mut Vec<Held>, _: &dyn Fn(())| {
            phones[0].0.set(7);
            Ok(std::thread::current().id())
        };
        assert_eq!(again.ask(count, |()| {}).unwrap(), there);
        drop(cable);
        assert!(dropped.try_recv().is_err(), "a copy still runs");
        drop(again);
        assert_eq!(dropped.recv(), Ok(7));
    }

    #[test]
    fn a_thread_that_fell_over_is_an_error_and_not_a_wait() {
        let cable = Cable::<()>::start();
        let fall = |_: &mut Vec<()>, _: &dyn Fn(())| -> Result<()> { std::panic::resume_unwind(Box::new(())) };
        assert!(cable.ask(fall, |()| {}).is_err());
        assert!(cable.ask(|_, _: &dyn Fn(())| Ok(()), |()| {}).is_err());
    }

    #[test]
    fn nothing_is_ticked_by_itself_and_a_group_ticks_whole() {
        let screenshot = Item { is_screenshot: Some(true), ..item("shot", 5) };
        let mut photos = Photos::new(vec![item("a", 10), item("b", 20), screenshot]);
        assert_eq!((photos.rows(), photos.sum()), (vec![Row::Pile(0), Row::Pile(1)], (0, 0)));
        photos.piles[1].is_open = true;
        assert_eq!(photos.rows()[1..], [Row::Pile(1), Row::Item(1, 0), Row::Item(1, 1)]);
        photos.turn(Row::Item(1, 0), true);
        assert_eq!((photos.tick(0), photos.tick(1), photos.sum()), (Tick::Off, Tick::Some, (1, 20)));
        photos.turn(Row::Pile(1), true);
        assert_eq!((photos.tick(1), photos.chosen().len()), (Tick::On, 2));
        photos.turn(Row::Pile(1), false);
        assert!(photos.chosen().is_empty());
    }

    #[test]
    fn only_what_deletes_asks_first() {
        let phone = Phone { name: "Pixel".into(), why_not_delete: None, uses_icloud_photos: false };
        let items = [item("a", 1_000_000), item("b", 2_000_000)];
        assert_eq!(Errand::Copy("/p".into()).question(&items, &phone), None);
        let (title, texts, confirm) = Errand::CopyThenDelete("/p".into()).question(&items, &phone).unwrap();
        assert_eq!(title, format!("Copy 2 items (3 MB) to {}, then delete them from Pixel?", text::path("/p")));
        assert!(texts[1].contains("nothing can put them back") && confirm == "Copy and Delete");
        assert_eq!(Errand::Delete.question(&items, &phone).unwrap().0, "Delete 2 items (3 MB) from Pixel?");
        assert_eq!(Errand::Delete.title(&phone), "Deleting from Pixel");
        assert_eq!((listed(&items).len(), summary((0, 0))), (2, "Nothing ticked".into()));
    }

    #[test]
    fn a_folder_has_to_be_a_whole_path() {
        assert_eq!((folder(""), folder("Pictures")), (None, None));
        assert!(folder("~/Pictures").is_some_and(|folder| folder.ends_with("/Pictures")));
    }

    #[test]
    fn what_stayed_is_said_with_its_reason() {
        let problem = Some("It\u{1b} moved".into());
        let went = Outcome { copied: 2, deleted: 1, freed: 2_000_000, kept: 1, unknown: 0, problem };
        let said = "Copied 2 items. Deleted 1 item from the phone, 2 MB freed there. 1 item stayed on the phone. It\u{FFFD} moved";
        assert_eq!(outcome(&went, false).unwrap_err(), said);
        // Stopping it hides nothing.
        assert_eq!(outcome(&went, true).unwrap_err().replace("Then it was stopped. ", ""), said);
        let only_stopped = Outcome { problem: None, ..went };
        assert!(outcome(&only_stopped, true).unwrap().ends_with("1 item stayed on the phone. Then it was stopped."));
        assert_eq!(outcome(&Outcome { copied: 1, ..Outcome::default() }, true).unwrap(), "Copied 1 item.");
        assert_eq!(outcome(&Outcome::default(), true).unwrap(), "Stopped before anything was done.");
        let kept = Outcome { kept: 3, ..Outcome::default() };
        assert_eq!(outcome(&kept, true).unwrap(), "Stopped before anything was done.");
        let quiet = Outcome { unknown: 1, problem: Some("Look for it.".into()), ..Outcome::default() };
        for was_stopped in [false, true] {
            assert!(outcome(&quiet, was_stopped).unwrap_err().contains("1 item may be gone from it or not."));
            assert!(outcome(&quiet, was_stopped).unwrap_err().ends_with("Look for it."));
        }
        assert_eq!(told(&Step::Copying(1), 4), ("Copying 2 of 4".into(), Some(0.25)));
    }
}
