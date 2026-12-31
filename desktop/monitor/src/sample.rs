//! Reads the system on a thread of its own. The window only ever sees finished samples.
use crate::names::Names;
use std::{
    collections::HashMap,
    fs,
    sync::Arc,
    time::{Duration, Instant},
};
use sysinfo::{Disks, Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System, UpdateKind, Users};

pub const EVERY: Duration = Duration::from_secs(2);

/// A process, or a program with all of its processes.
#[derive(Clone, Debug)]
pub struct Row {
    /// As Start has it, or that of its file.
    pub name: Arc<str>,
    /// Which program it is: two may have the same name.
    pub app: Arc<str>,
    /// Ending it takes the whole session with it.
    pub holds_session: bool,
    /// With when each began: a number is used again after its process ends.
    pub pids: Vec<(u32, u64)>,
    /// Out of a hundred for the whole machine.
    pub cpu: f32,
    pub memory: u64,
    pub user: Arc<str>,
    pub command: Arc<str>,
    pub mine: bool,
}

impl Row {
    pub fn began(&self) -> u64 {
        self.pids.iter().map(|p| p.1).min().unwrap_or_default()
    }
}

fn holds_session(pid: u32, file: &str) -> bool {
    pid == 1 || matches!(file, "varco-shell" | "varco-panel" | "varco-session" | "niri" | "sway" | "systemd" | "dbus-daemon" | "dbus-broker" | "seatd" | "gnome-shell" | "Xwayland")
}

#[derive(Clone, Debug, Default)]
pub struct Volume {
    pub place: String,
    pub used: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Sample {
    pub cpu: f32,
    pub cores: Vec<f32>,
    pub processor: String,
    pub used: u64,
    pub total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    /// Bytes in a second.
    pub received: f64,
    pub sent: f64,
    pub read: f64,
    pub written: f64,
    pub volumes: Vec<Volume>,
    pub uptime: u64,
    pub processes: Vec<Row>,
}

/// Bytes read and written since the start by whole disks: a partition or a mapped device would count twice.
fn disk_bytes(stats: &str, whole: impl Fn(&str) -> bool) -> (u64, u64) {
    stats.lines().fold((0, 0), |(read, written), line| {
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts.get(2) {
            Some(name) if parts.len() > 9 && whole(name) => {
                let sectors = |i: usize| parts[i].parse::<u64>().unwrap_or_default() * 512;
                (read + sectors(5), written + sectors(9))
            }
            _ => (read, written),
        }
    })
}

fn whole_disk(name: &str) -> bool {
    !["loop", "ram", "zram", "dm-", "md", "sr", "fd"].iter().any(|p| name.starts_with(p)) && fs::exists(format!("/sys/block/{name}")).unwrap_or(false)
}

pub struct Sampler {
    system: System,
    networks: Networks,
    disks: Disks,
    users: Users,
    disk: (u64, u64),
    at: Instant,
    own: Option<sysinfo::Uid>,
    names: Names,
}

impl Sampler {
    pub fn new() -> Self {
        let mut this = Self {
            system: System::new(),
            networks: Networks::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list(),
            users: Users::new_with_refreshed_list(),
            disk: disk_bytes(&fs::read_to_string("/proc/diskstats").unwrap_or_default(), whole_disk),
            at: Instant::now(),
            own: None,
            names: Names::read(),
        };
        this.refresh();
        this.own = sysinfo::get_current_pid().ok().and_then(|pid| this.system.process(pid)?.user_id().cloned());
        this
    }

    fn refresh(&mut self) {
        self.system.refresh_memory();
        self.system.refresh_cpu_usage();
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            ProcessRefreshKind::new().with_cpu().with_memory().with_user(UpdateKind::OnlyIfNotSet).with_cmd(UpdateKind::OnlyIfNotSet).with_exe(UpdateKind::OnlyIfNotSet),
        );
    }

    pub fn take(&mut self) -> Sample {
        self.refresh();
        self.networks.refresh();
        self.disks.refresh();
        let seconds = self.at.elapsed().as_secs_f64().max(0.001);
        self.at = Instant::now();
        let disk = disk_bytes(&fs::read_to_string("/proc/diskstats").unwrap_or_default(), whole_disk);
        let rate = |now: u64, before: u64| now.saturating_sub(before) as f64 / seconds;
        let (read, written) = (rate(disk.0, self.disk.0), rate(disk.1, self.disk.1));
        self.disk = disk;
        let (received, sent) = self.networks.list().iter().filter(|(name, _)| *name != "lo").fold((0, 0), |sum, (_, n)| (sum.0 + n.received(), sum.1 + n.transmitted()));

        let cores = self.system.cpus().len().max(1) as f32;
        let names: HashMap<_, Arc<str>> = self.users.list().iter().map(|u| (u.id().clone(), u.name().into())).collect();
        let nobody: Arc<str> = "".into();
        let processes = self
            .system
            .processes()
            .iter()
            .filter(|(_, p)| p.thread_kind().is_none())
            .map(|(pid, p)| {
                // The kernel cuts a name at 15 letters. The file says it whole, unless it runs somebody else's script.
                let short = p.name().to_string_lossy();
                let file = p.exe().and_then(|e| e.file_name()).map(|f| f.to_string_lossy()).filter(|f| short.len() >= 15 && f.starts_with(&*short));
                let file = file.as_deref().unwrap_or(&short);
                let app = self.names.of(file, p.exe(), p.cmd());
                Row {
                    name: app.map_or(file, |app| &app.name).into(),
                    app: app.map_or(file, |app| &app.id).into(),
                    holds_session: holds_session(pid.as_u32(), file),
                    pids: vec![(pid.as_u32(), p.start_time())],
                    cpu: p.cpu_usage() / cores,
                    memory: p.memory(),
                    user: p.user_id().and_then(|id| names.get(id)).unwrap_or(&nobody).clone(),
                    command: p.cmd().iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ").into(),
                    mine: self.own.is_some() && p.user_id() == self.own.as_ref(),
                }
            })
            .collect();
        let mut volumes: Vec<Volume> = Vec::new();
        for disk in self.disks.list() {
            let place = disk.mount_point().to_string_lossy().into_owned();
            let system = ["/boot", "/snap", "/run", "/var/lib/docker"].iter().any(|p| place.starts_with(p));
            // The same disk under two names is one.
            if disk.total_space() == 0 || system || volumes.iter().any(|v| v.total == disk.total_space()) {
                continue;
            }
            volumes.push(Volume { place, used: disk.total_space() - disk.available_space(), total: disk.total_space() });
        }
        Sample {
            cpu: self.system.global_cpu_usage(),
            cores: self.system.cpus().iter().map(|c| c.cpu_usage()).collect(),
            processor: self.system.cpus().first().map(|c| c.brand().trim().to_owned()).unwrap_or_default(),
            used: self.system.used_memory(),
            total: self.system.total_memory(),
            swap_used: self.system.used_swap(),
            swap_total: self.system.total_swap(),
            received: received as f64 / seconds,
            sent: sent as f64 / seconds,
            read,
            written,
            volumes,
            uptime: System::uptime(),
            processes,
        }
    }
}

/// The processes of one program together.
pub fn apps(processes: &[Row]) -> Vec<Row> {
    let mut at: HashMap<(&str, &str), usize> = HashMap::new();
    let mut apps: Vec<Row> = Vec::new();
    // The kernel's own have no command: they are work of the system, not programs.
    for p in processes.iter().filter(|p| !p.command.is_empty()) {
        match at.get(&(&*p.app, &*p.user)) {
            Some(i) => {
                let app = &mut apps[*i];
                app.pids.extend(&p.pids);
                app.cpu += p.cpu;
                app.memory += p.memory;
                app.holds_session |= p.holds_session;
            }
            None => {
                at.insert((&p.app, &p.user), apps.len());
                apps.push(p.clone());
            }
        }
    }
    apps
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Order {
    Name,
    Pid,
    #[default]
    Cpu,
    Memory,
}

pub fn matches(row: &Row, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || row.name.to_lowercase().contains(&query)
        || row.command.to_lowercase().contains(&query)
        || row.pids.iter().any(|p| p.0.to_string().starts_with(&query))
}

pub fn sort(rows: &mut [Row], order: Order, reverse: bool) {
    rows.sort_by(|a, b| {
        let by = match order {
            Order::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            Order::Pid => a.pids[0].0.cmp(&b.pids[0].0),
            Order::Cpu => b.cpu.total_cmp(&a.cpu),
            Order::Memory => b.memory.cmp(&a.memory),
        };
        let by = if reverse { by.reverse() } else { by };
        by.then_with(|| b.memory.cmp(&a.memory)).then_with(|| a.pids[0].cmp(&b.pids[0]))
    });
}

/// Keeps `rows` where `before` had them, so that nothing moves under the pointer. New ones go last.
pub fn hold(rows: &mut [Row], before: &[Row]) {
    let place: HashMap<(u32, u64), usize> = before.iter().enumerate().flat_map(|(i, r)| r.pids.iter().map(move |p| (*p, i))).collect();
    rows.sort_by_key(|r| r.pids.iter().filter_map(|p| place.get(p)).min().copied().unwrap_or(usize::MAX));
}

/// Asks the processes to end, or ends them. Returns how many could not be told.
pub fn end(pids: &[(u32, u64)], force: bool) -> usize {
    let ids: Vec<Pid> = pids.iter().map(|p| Pid::from_u32(p.0)).collect();
    let mut system = System::new();
    system.refresh_processes_specifics(ProcessesToUpdate::Some(&ids), ProcessRefreshKind::new());
    let signal = if force { Signal::Kill } else { Signal::Term };
    pids.iter()
        .filter(|(pid, began)| {
            // The number may be another process by now.
            system.process(Pid::from_u32(*pid)).filter(|p| p.start_time() == *began).is_some_and(|p| !p.kill_with(signal).unwrap_or_else(|| p.kill()))
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, pid: u32, cpu: f32, memory: u64) -> Row {
        Row { name: name.into(), app: name.into(), holds_session: false, pids: vec![(pid, 7)], cpu, memory, user: "ada".into(), command: format!("/usr/bin/{name}").into(), mine: true }
    }

    fn names(rows: &[Row]) -> Vec<(&str, u32)> {
        rows.iter().map(|r| (&*r.name, r.pids[0].0)).collect()
    }

    #[test]
    fn programs_add_up_and_rows_sort_and_stay() {
        let mut rows = vec![row("web", 30, 2., 50), row("notes", 12, 1., 90), row("web", 31, 4., 60), Row { command: "".into(), ..row("kworker", 2, 9., 0) }];
        let grouped = apps(&rows);
        assert_eq!(grouped.len(), 2);
        assert_eq!((grouped[0].cpu, grouped[0].memory, grouped[0].pids.len()), (6., 110, 2));
        sort(&mut rows, Order::Cpu, false);
        assert_eq!(names(&rows), [("kworker", 2), ("web", 31), ("web", 30), ("notes", 12)]);
        sort(&mut rows, Order::Name, true);
        assert_eq!(rows[0].pids[0].0, 31);
        sort(&mut rows, Order::Pid, false);
        let before = rows.clone();
        let mut next = vec![row("new", 99, 50., 1), row("web", 31, 80., 60), row("notes", 12, 0., 90)];
        hold(&mut next, &before);
        assert_eq!(names(&next), [("notes", 12), ("web", 31), ("new", 99)]);
        assert!(matches(&rows[1], "12") && matches(&rows[1], "NOT") && !matches(&rows[1], "2"));
    }

    #[test]
    fn only_whole_disks_count() {
        let stats = "   8 0 sda 1 0 10 0 1 0 20 0 0 0 0\n   8 1 sda1 1 0 10 0 1 0 20 0 0 0 0\n   7 0 loop0 1 0 10 0 1 0 20 0 0 0 0\n";
        assert_eq!(disk_bytes(stats, |name| name == "sda"), (5120, 10240));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn ends_the_process_it_was_shown_and_no_other() {
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let mut sampler = Sampler::new();
        let sample = sampler.take();
        let shown = sample.processes.iter().find(|p| p.pids[0].0 == child.id()).unwrap().clone();
        assert!(shown.mine && &*shown.name == "sleep" && &*shown.command == "sleep 60");
        let (pid, began) = shown.pids[0];
        assert_eq!(end(&[(pid, began + 5)], true), 0);
        assert!(child.try_wait().unwrap().is_none());
        assert_eq!(end(&shown.pids, false), 0);
        assert!(!child.wait().unwrap().success());
        assert!(sample.total > 0 && !sample.cores.is_empty());
    }
}
