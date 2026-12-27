use super::{ACTIONS, Action, Bindings, Chord, Hotkeys};
use std::{sync::mpsc, thread};

#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::*;
    pub struct Backend;
    pub struct Wake;

    impl Backend {
        pub fn open() -> Option<(Self, Wake)> {
            None
        }
        pub fn wait(&mut self) -> Option<Event> {
            None
        }
        pub fn set(&mut self, _: usize, _: Option<Chord>) -> bool {
            false
        }
    }
    impl Wake {
        pub fn signal(&self) -> bool {
            false
        }
    }
}

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
enum Event {
    Configure,
    Press(usize),
}

type Request = (Bindings, mpsc::Sender<Bindings>);

struct Worker {
    wake: platform::Wake,
    requests: mpsc::Sender<Request>,
    thread: thread::JoinHandle<()>,
}

pub struct Manager {
    worker: Option<Worker>,
}

// Release changed bindings first to allow swaps. Keep unrelated keys registered,
// and retry failed registrations on the next apply.
fn reconcile(
    active: &mut Bindings,
    desired: Bindings,
    mut set: impl FnMut(usize, Option<Chord>) -> bool,
) {
    for (i, key) in active.iter_mut().enumerate() {
        if key.is_some() && *key != desired[i] && set(i, None) {
            *key = None;
        }
    }
    for (i, key) in active.iter_mut().enumerate() {
        if key.is_none() && desired[i].is_some() && set(i, desired[i]) {
            *key = desired[i];
        }
    }
}

impl Manager {
    /// The callback runs on the registration thread. Dispatch UI work through a Slint weak handle.
    pub fn new(notify: impl Fn(Action) + Send + 'static) -> Self {
        let (requests, rx) = mpsc::channel::<Request>();
        let (ready, startup) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("marqaba-hotkeys".into())
            .spawn(move || {
                let Some((mut backend, wake)) = platform::Backend::open() else {
                    return;
                };
                if ready.send(wake).is_err() {
                    return;
                }
                let mut active = [None; ACTIONS.len()];
                let mut wanted = active;
                'events: while let Some(event) = backend.wait() {
                    match event {
                        Event::Configure => loop {
                            // The queue is authoritative. A wake can be repeated, or a
                            // previous wake may have failed while the queue was full.
                            let (desired, reply) = match rx.try_recv() {
                                Ok(request) => request,
                                Err(mpsc::TryRecvError::Empty) => break,
                                Err(mpsc::TryRecvError::Disconnected) => break 'events,
                            };
                            wanted = desired;
                            reconcile(&mut active, desired, |i, key| backend.set(i, key));
                            let _ = reply.send(active);
                        },
                        Event::Press(i) if active[i].is_some() && active[i] == wanted[i] => {
                            notify(ACTIONS[i])
                        }
                        Event::Press(_) => (),
                    }
                }
                reconcile(&mut active, [None; ACTIONS.len()], |i, key| {
                    backend.set(i, key)
                });
            });
        let worker = thread.ok().and_then(|thread| {
            startup.recv().ok().map(|wake| Worker {
                wake,
                requests,
                thread,
            })
        });
        Self { worker }
    }

    /// Returns a localized status for the dashboard. An empty string clears previous errors.
    pub fn apply(&mut self, config: &Hotkeys, arabic: bool) -> String {
        let (desired, invalid) = config.bindings();
        let result = self.worker.as_ref().and_then(|w| {
            let (reply, response) = mpsc::channel();
            w.requests.send((desired, reply)).ok()?;
            w.wake.signal().then(|| response.recv().ok()).flatten()
        });
        if result.is_none() && desired.iter().any(Option::is_some) {
            return if arabic {
                "الاختصارات العامة غير متاحة في هذه الجلسة. تعمل الاختصارات المحلية عند تنشيط الجزيرة."
            } else {
                "Global shortcuts are unavailable in this session. Local shortcuts still work on the island."
            }.into();
        }
        if invalid {
            return if arabic {
                "تم تعطيل الاختصارات غير الصالحة أو المكررة."
            } else {
                "Invalid or duplicate shortcuts have been disabled."
            }
            .into();
        }
        let active = result.unwrap_or_default();
        let failed = desired
            .iter()
            .zip(active)
            .filter(|(key, actual)| **key != *actual)
            .filter_map(|(&key, actual)| key.or(actual).map(Chord::name))
            .collect::<Vec<_>>();
        if failed.is_empty() {
            String::new()
        } else if arabic {
            format!(
                "تعذّر تسجيل هذه الاختصارات أو تحريرها. قد تكون محجوزة. {}",
                failed.join("، ")
            )
        } else {
            format!(
                "Could not register or release these shortcuts. They may be reserved. {}",
                failed.join(", ")
            )
        }
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            drop(worker.requests);
            if worker.wake.signal() {
                let _ = worker.thread.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebinds_release_before_swaps_and_retry_only_failed_keys() {
        let mut active = Hotkeys::default().bindings().0;
        let mut desired = active;
        desired.swap(0, 1);
        desired[3] = None;
        let mut ops = vec![];
        reconcile(&mut active, desired, |i, key| {
            ops.push((i, key));
            i != 1 || key.is_none()
        });
        assert_eq!(
            ops,
            [
                (0, None),
                (1, None),
                (3, None),
                (0, desired[0]),
                (1, desired[1])
            ]
        );
        assert!(active[1].is_none());
        reconcile(&mut active, desired, |i, key| {
            assert_eq!((i, key), (1, desired[1]));
            true
        });
        assert_eq!(active, desired);
        reconcile(&mut active, desired, |_, _| panic!("no changes"));
        reconcile(&mut active, [None; ACTIONS.len()], |_, key| key.is_none());
        assert!(active.iter().all(Option::is_none));
    }
}
