//! A pretend kernel. It carries out what the engine asks, and checks every order
//! against its own records rather than the engine's.

use std::collections::{HashMap, HashSet};

use chos_abi::call::Status;
use chos_abi::capability::{Capability, Issuer, Rights};

use crate::commands::{Reply, command};
use crate::define::Fault;
use crate::engine::{ACTIONS, Action, Begin, Cause, Engine, Fact, Order, permit};
use crate::service::{Answer, Code, State};
use crate::text::{Name, Page, Text};

pub const ISSUER: Issuer = Issuer { machine: 0, boot: 1 };
pub const ADMIN: Capability = permit(ISSUER, 0, Rights::READ.or(Rights::WRITE).or(Rights::RUN));
/// Friday 18 December 2026, 12:00 UTC.
pub const NOON: u64 = 1_797_595_200;

pub fn empty() -> Box<Engine> {
    // SAFETY: zero bytes are a valid empty engine.
    unsafe { Box::<Engine>::new_zeroed().assume_init() }
}

pub fn name(text: &str) -> Name {
    let mut name = Name::new();
    name.add(text.as_bytes());
    name
}

/// What the test knows about a service, taken from its file and not the engine.
#[derive(Clone, Default, Debug)]
pub struct Known {
    pub needs: Vec<String>,
    pub conflicts: Vec<String>,
    pub signals: bool,
    pub restarts: usize,
    pub window_ms: u64,
}

impl Known {
    fn read(text: &str) -> (String, bool, Known) {
        let mut known = Known { restarts: 5, window_ms: 600_000, ..Default::default() };
        let mut name = String::new();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            let list = || value.split(',').map(|v| v.trim().to_string()).collect::<Vec<_>>();
            match key.trim() {
                "name" => name = value.into(),
                "needs" => known.needs.extend(list()),
                "conflicts" => known.conflicts.extend(list()),
                "ready" => known.signals = value == "signal",
                "restart-limit" => {
                    let (count, window) = value.split_once(" in ").unwrap();
                    known.restarts = count.parse().unwrap();
                    known.window_ms = crate::text::parse_time(window.as_bytes()).unwrap();
                }
                _ => {}
            }
        }
        (name, text.contains("[task]"), known)
    }
}

/// A program that the pretend kernel runs.
#[derive(Clone, Debug)]
pub struct Job {
    pub job: u64,
    pub name: String,
    pub is_task: bool,
    /// The kernel has said that it runs.
    pub confirmed: bool,
    pub ready: bool,
    pub asked: bool,
    pub ended: bool,
}

pub struct Sim {
    pub engine: Box<Engine>,
    pub up_ms: u64,
    pub utc: u64,
    pub zone: i32,
    pub known: HashMap<String, Known>,
    pub jobs: Vec<Job>,
    /// When each service was restarted automatically since a person started it.
    pub restarts: HashMap<String, Vec<u64>>,
    /// What the test disabled.
    pub disabled: HashSet<String>,
    pub starts: u64,
    pub last_order: Option<Action>,
}

impl Sim {
    /// An engine with nothing in it yet, at noon.
    pub fn new() -> Sim {
        let mut sim = Sim {
            engine: empty(),
            up_ms: 0,
            utc: NOON,
            zone: 0,
            known: HashMap::new(),
            jobs: vec![],
            restarts: HashMap::new(),
            disabled: HashSet::new(),
            starts: 0,
            last_order: None,
        };
        sim.pass(0);
        sim
    }

    /// Installs short files and starts. `a needs=b` stands for a service `a`
    /// with that setting.
    pub fn with(services: &[&str]) -> Sim {
        let mut sim = Sim::new();
        for service in services {
            sim.add(service);
        }
        sim.engine.begin(Begin::PowerOn);
        sim
    }

    pub fn file(short: &str) -> String {
        let mut words = short.split(';').map(str::trim);
        let name = words.next().unwrap();
        let mut file =
            format!("[service]\nname = {name}\nprogram = /bin/{name}\naccount = system\n");
        for word in words {
            file += word;
            file.push('\n');
        }
        file
    }

    pub fn add(&mut self, short: &str) {
        self.install(&Sim::file(short)).unwrap();
    }

    pub fn install(&mut self, text: &str) -> Result<(), String> {
        let mut fault = Fault::NONE;
        if self.engine.install(&ADMIN, text.as_bytes(), &mut fault) {
            let (name, is_task, known) = Known::read(text);
            if !is_task {
                self.known.insert(name, known);
            }
            return Ok(());
        }
        let mut out = Text::<400>::new();
        fault.write(&mut out);
        Err(format!("{out:?}"))
    }

    pub fn row(&self, name: &str) -> usize {
        self.engine.find_service(name.as_bytes()).unwrap_or_else(|| panic!("no service {name}"))
    }

    pub fn state(&self, name: &str) -> State {
        self.engine.state(self.row(name))
    }

    pub fn why(&self, name: &str) -> String {
        let mut out = Text::<200>::new();
        self.engine.explain(self.row(name), &mut out);
        format!("{out:?}")
    }

    pub fn start(&mut self, name: &str) -> Answer {
        let row = self.row(name);
        let answer = self.request(|engine| engine.start_service(&ADMIN, row));
        if answer.code == Code::Done {
            self.restarts.remove(name);
        }
        answer
    }

    /// Makes a request for a person. What was not wanted before gets a fresh count
    /// of its restarts.
    pub fn request<T>(&mut self, ask: impl FnOnce(&mut Engine) -> T) -> T {
        let before = self.engine.wanted;
        let answer = ask(&mut self.engine);
        self.forget_restarts(self.engine.wanted & !before);
        answer
    }

    fn forget_restarts(&mut self, set: u64) {
        for i in (0..64).filter(|i| set >> i & 1 != 0) {
            self.restarts.remove(&format!("{:?}", self.engine.services[i].about.name));
        }
    }

    pub fn stop(&mut self, name: &str) -> Answer {
        let row = self.row(name);
        self.engine.stop_service(&ADMIN, row)
    }

    pub fn restart(&mut self, name: &str) -> Answer {
        let row = self.row(name);
        let answer = self.request(|engine| engine.restart_service(&ADMIN, row));
        if answer.code == Code::Done {
            self.restarts.remove(name);
        }
        answer
    }

    /// Lets time pass on both clocks, in one step.
    pub fn pass(&mut self, ms: u64) {
        self.up_ms += ms;
        let utc = if self.utc == 0 { 0 } else { self.utc + self.up_ms / 1000 };
        self.fact(&Fact::time(self.up_ms, utc, self.zone));
    }

    pub fn fact(&mut self, fact: &Fact) -> Status {
        let (wanted, failed) = (self.engine.wanted, self.engine.failed);
        // Nothing but a person gives a service its restarts back, so nothing is
        // forgotten here.
        let status = self.engine.fact(fact);
        let new = self.engine.wanted & !wanted;
        let timetable = self.engine.tasks.iter().any(|t| !t.plan.service.is_empty());
        assert!(new & failed == 0 || timetable, "a failed service came back by itself");
        assert!(self.engine.actions_waiting() as usize <= ACTIONS);
        status
    }

    /// Takes every waiting order and checks it. Returns them as short text.
    pub fn orders(&mut self) -> Vec<String> {
        let mut orders = vec![];
        while let Some(action) = self.engine.next_action() {
            orders.push(self.take(action));
        }
        orders
    }

    fn live(&self, name: &str) -> bool {
        self.jobs.iter().any(|j| !j.is_task && j.name == name)
    }

    /// Checks one order against our own records, and carries it out.
    pub fn take(&mut self, action: Action) -> String {
        self.last_order = Some(action);
        let Action { order, job, .. } = action;
        if matches!(order, Order::PowerOff | Order::Reboot) {
            assert_eq!(action.value as usize, self.jobs.len(), "wrong count at shutdown");
            return format!("{} {}", text(order.word()), action.value);
        }
        if order == Order::Start {
            let about = self.engine.program(job).expect("a start for no program");
            let name = format!("{:?}", about.name);
            let is_task = job & 0xff >= 64;
            assert!(self.jobs.iter().all(|j| j.job != job), "a job number was used twice");
            if !is_task {
                self.check_start(&name, action.restart != 0);
            }
            self.starts += 1;
            self.jobs.push(Job {
                job,
                name: name.clone(),
                is_task,
                confirmed: false,
                ready: false,
                asked: false,
                ended: false,
            });
            return format!("start {name}");
        }
        let at = self.jobs.iter().position(|j| j.job == job).expect("an order for no job");
        let (name, is_task) = (self.jobs[at].name.clone(), self.jobs[at].is_task);
        if order == Order::AskStop {
            assert!(!self.jobs[at].asked, "{name} was asked to stop twice");
            self.jobs[at].asked = true;
            self.jobs[at].ready = false;
            if !is_task {
                for (other, known) in &self.known {
                    let needs = known.needs.contains(&name);
                    assert!(!needs || !self.live(other), "{name} stops while {other} needs it");
                }
            }
            return format!("stop {name}");
        }
        self.jobs[at].ended = true;
        self.jobs[at].ready = false;
        format!("end {name}")
    }

    fn check_start(&mut self, name: &str, restart: bool) {
        assert!(!self.live(name), "a second copy of {name}");
        assert!(!self.disabled.contains(name), "{name} starts, but it is disabled");
        let known = &self.known[name];
        for need in &known.needs {
            let ready = self.jobs.iter().any(|j| !j.is_task && j.name == *need && j.ready);
            assert!(ready, "{name} starts before {need} is ready");
        }
        for (other, rules) in &self.known {
            let rivals =
                known.conflicts.contains(other) || rules.conflicts.contains(&name.to_string());
            assert!(!rivals || !self.live(other), "{name} starts together with {other}");
        }
        if restart {
            let times = self.restarts.entry(name.into()).or_default();
            times.push(self.up_ms);
            let recent = times.iter().filter(|&&at| at + known.window_ms > self.up_ms).count();
            assert!(recent <= known.restarts, "{name} was restarted {recent} times");
        }
    }

    pub fn job(&self, name: &str) -> u64 {
        let job = self.jobs.iter().find(|j| j.name == name);
        job.unwrap_or_else(|| panic!("{name} has no job")).job
    }

    pub fn started(&mut self, name: &str) {
        let job = self.job(name);
        self.started_job(job);
    }

    pub fn started_job(&mut self, job: u64) {
        let entry = self.jobs.iter_mut().find(|j| j.job == job).unwrap();
        entry.confirmed = true;
        let signals = self.known.get(&entry.name).is_some_and(|k| k.signals);
        entry.ready = !entry.is_task && !signals && !entry.asked && !entry.ended;
        assert_eq!(self.fact(&Fact::started(job, job + 1000)), Status::Ok);
    }

    pub fn ready(&mut self, name: &str) {
        let job = self.job(name);
        self.ready_job(job);
    }

    pub fn ready_job(&mut self, job: u64) {
        let entry = self.jobs.iter_mut().find(|j| j.job == job).unwrap();
        entry.ready |= entry.confirmed && !entry.is_task && !entry.asked && !entry.ended;
        assert_eq!(self.fact(&Fact::ready(job)), Status::Ok);
    }

    pub fn ended(&mut self, name: &str, code: u32) {
        let job = self.job(name);
        self.ended_job(job, Cause::Exit, code);
    }

    pub fn ended_job(&mut self, job: u64, cause: Cause, code: u32) {
        self.jobs.retain(|j| j.job != job);
        assert_eq!(self.fact(&Fact::ended(job, cause, code)), Status::Ok);
    }

    /// Plays a kernel and programs that always do as they are told, until nothing
    /// is left to do. Returns all the orders, in order.
    pub fn obey(&mut self) -> Vec<String> {
        let mut all = vec![];
        loop {
            let orders = self.orders();
            let mut busy = !orders.is_empty();
            all.extend(orders);
            for job in self.jobs.clone() {
                if job.asked || job.ended {
                    self.ended_job(job.job, Cause::Exit, 0);
                } else if !job.confirmed {
                    self.started_job(job.job);
                    self.ready_job(job.job);
                } else {
                    continue;
                }
                busy = true;
            }
            if !busy {
                return all;
            }
        }
    }

    pub fn command(&mut self, line: &str) -> (u32, String) {
        let (reply, text) = self.command_as(&ADMIN, line, 0);
        (reply.code, text)
    }

    pub fn command_as(&mut self, who: &Capability, line: &str, after: u64) -> (Reply, String) {
        let mut page = Box::new(Page::new());
        let reply = command(&mut self.engine, who, line.as_bytes(), after, &mut page);
        (reply, text(page.bytes()))
    }
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}
