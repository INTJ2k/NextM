use super::{
    Client, Duration, Identity, Instant, ObjectKind, PlayerState, flags, server, thread, until,
};
use server::{Handle, auto_population::Director, world_peds::READY};

fn install(h: &Handle) {
    let mut spots = Vec::new();
    for (kind, y) in [("road", 45), ("foot", -45)] {
        for x in [-24, 0, 24, 48] {
            spots.push(serde_json::json!({"kind":kind,"pos":[x,y,1],"heading":0}));
        }
    }
    let d = Director::from_json(&serde_json::to_string(&spots).unwrap(), 4, 4).unwrap();
    assert!(h.install_population(d));
}

pub(super) struct Street {
    // Shared NPC, car if driving, initial position, model and car model.
    rows: Vec<(u32, Option<u32>, [f32; 3], u64, u64)>,
}

impl Street {
    fn capture(h: &Handle, count: usize) -> Self {
        until("active population", || {
            let p = h.world_peds();
            p.len() == 2 * count
                && p.iter().all(|v| v.holder.is_some())
                && h.world_cars().iter().filter(|c| c.holder.is_some()).count() == count
        });
        let p = h.world_peds();
        assert_eq!(p.iter().filter(|v| v.spec.car.is_some()).count(), count);
        let rows = p
            .into_iter()
            .map(|v| {
                assert_eq!(v.spec.task["kind"], "wander");
                let car = v.spec.car.map(|(id, seat)| {
                    assert_eq!(seat, -1);
                    assert_eq!(h.world_car(id).unwrap().holder, v.holder);
                    id
                });
                (
                    v.id,
                    car,
                    v.spec.pos,
                    v.spec.model,
                    car.map_or(0, |id| h.world_car(id).unwrap().model),
                )
            })
            .collect();
        Self { rows }
    }

    fn visible(&self, c: &Client) -> bool {
        c.with_view(|v| {
            self.rows.iter().all(|&(id, car, _, model, vehicle)| {
                v.objects.get(&id).is_some_and(|o| {
                    o.is_script_ped() && o.model == model
                        && car.is_none_or(|k| {
                            v.objects.get(&k).is_some_and(|a| {
                                a.owner == o.owner && a.kind == ObjectKind::Vehicle && a.model == vehicle
                            })
                        })
                })
            })
        })
    }

    // Two stale objects can agree with each other. Compare every replica
    // against the server after a transfer, including the car and driver.
    fn converged(&self, h: &Handle, clients: &[Client]) -> bool {
        let peds = h.world_peds();
        self.rows.iter().all(|&(id, car, ..)| {
            let Some(owner) = peds.iter().find(|p| p.id == id).and_then(|p| p.holder) else {
                return false;
            };
            clients.iter().all(|c| c.with_view(|v| {
                [Some(id), car].into_iter().flatten().all(|key| {
                    v.objects.get(&key).is_some_and(|o| o.owner == owner)
                })
            }))
        })
    }

    fn gone(&self, clients: &[Client]) -> bool {
        clients.iter().all(|c| c.with_view(|v| {
            self.rows.iter().all(|&(id, car, ..)| {
                [Some(id), car].into_iter().flatten().all(|key| {
                    !v.objects.contains_key(&key) && !v.object_states.contains_key(&key)
                })
            })
        }))
    }

    fn check(&self, h: &Handle) {
        let p = h.world_peds();
        assert_eq!(p.len(), self.rows.len());
        assert_eq!(h.world_cars().len(), self.rows.len() / 2);
        for &(id, car, ..) in &self.rows {
            let v = p.iter().find(|v| v.id == id).expect("original NPC");
            assert!(v.holder.is_some());
            assert_eq!(v.spec.car.map(|v| v.0), car);
            if let Some(car) = car {
                assert_eq!(h.world_car(car).unwrap().holder, v.holder);
            }
        }
    }

    pub(super) fn start(h: &Handle, actors: &[Client], observer: &Client) -> Self {
        // Use a stable holder outside the later 12 reconnecting identities.
        actors[12].emit(READY, vec![]);
        actors[12].send_state(PlayerState {
            seq: 2,
            pos: [1., 0., 1.],
            health: 200,
            ..Default::default()
        });
        install(h);
        let street = Self::capture(h, 2);
        until("initial crowd saw same street", || {
            street.visible(observer) && actors.iter().all(|c| street.visible(c))
        });
        println!(
            "POP cold viewers={} cars=2 drivers=2 walkers=2",
            actors.len() + 1
        );
        street
    }

    pub(super) fn frame(&self, c: &Client, seq: u32, time: u32) {
        for &(id, car, mut pos, model, vehicle) in &self.rows {
            pos[0] += (time as f32 / 1200.).sin() * 5.;
            let send = |key, state| {
                let grant = c.with_view(|v| {
                    let o = v.objects.get(&key).unwrap();
                    assert_eq!(Some(o.owner), v.id);
                    o.owner_epoch
                });
                c.send_granted_object_state(key, grant, state);
            };
            if let Some(key) = car {
                send(
                    key,
                    PlayerState {
                        seq,
                        time,
                        pos,
                        model: vehicle,
                        vehicle,
                        health: 200,
                        ..Default::default()
                    },
                );
            }
            send(
                id,
                PlayerState {
                    seq,
                    time,
                    pos,
                    model,
                    health: 200,
                    vehicle,
                    flags: if car.is_some() {
                        flags::DRIVER | flags::IN_VEHICLE
                    } else {
                        0
                    },
                    seat_parent: car.unwrap_or(0),
                    seat: -1,
                    ..Default::default()
                },
            );
        }
    }

    pub(super) fn sample(&self, c: &Client, now: u32, ages: &mut Vec<u32>) {
        assert!(self.visible(c));
        c.with_view(|v| {
            for &(id, car, ..) in &self.rows {
                for key in [Some(id), car].into_iter().flatten() {
                    let (s, _) = v
                        .object_states
                        .get(&key)
                        .expect("missing automatic street motion");
                    // The relay assigns its own object sequence. The timestamp
                    // is the sender's measured wall clock for both 10 and 20 Hz.
                    let age = now.saturating_sub(s.time);
                    assert!(age <= 1000, "automatic object {key} is {age} ms old");
                    ages.push(age);
                    if key == id {
                        assert_eq!(s.seat_parent, car.unwrap_or(0));
                    }
                }
            }
        });
    }

    pub(super) fn finish(&self, h: &Handle, actors: &[Client], rejoined: &Client) {
        self.check(h);
        until("population restored after burst", || {
            self.visible(rejoined) && actors.iter().all(|c| self.visible(c))
        });
        println!(
            "POP after reconnect viewers={} original_entities=6",
            actors.len() + 1
        );
    }
}

#[test]
#[ignore = "local population threshold and transfer test"]
fn population_thresholds() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let srv = rt
        .block_on(server::start(
            server::ServerOptions {
                bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                max_players: 202,
                ..Default::default()
            },
            |_| {},
        ))
        .unwrap();
    let h = srv.handle();
    let mut clients = Vec::new();
    let mut existing = None;
    for n in [19, 20, 24, 25, 56, 200] {
        while clients.len() < n {
            let i = clients.len();
            let c = Client::connect(
                &srv.addr.to_string(),
                &format!("p{i}"),
                Identity::generate().unwrap(),
            )
            .unwrap();
            clients.push(c);
            if i % 10 == 9 {
                thread::sleep(Duration::from_millis(140));
            }
        }
        until("joined", || clients.iter().all(Client::joined));
        for c in &clients {
            c.emit(READY, vec![]);
        }
        let mut seq = n as u32 * 1000;
        until("all nearby", || {
            seq += 1;
            for c in &clients {
                c.send_state(PlayerState {
                    seq,
                    pos: [0., 0., 1.],
                    health: 200,
                    ..Default::default()
                });
            }
            thread::sleep(Duration::from_millis(50));
            clients.iter().all(|c| {
                h.player(c.with_view(|v| v.id.unwrap()))
                    .is_some_and(|(_, at)| at == Some([0., 0., 1.]))
            })
        });
        let street = existing.get_or_insert_with(|| {
            install(&h);
            Street::capture(&h, 3)
        });
        thread::sleep(Duration::from_millis(2100));
        street.check(&h);
        until("every viewer has all original IDs", || {
            clients.iter().all(|c| street.visible(c))
        });
        println!("STEP viewers={n} same_cars=3 same_drivers=3 same_walkers=3");
    }
    let street = existing.unwrap();
    let holder = h.world_peds()[0].holder.unwrap();
    let i = clients
        .iter()
        .position(|c| c.with_view(|v| v.id) == Some(holder))
        .unwrap();
    clients.swap_remove(i).close_for_now();
    until("new holders", || {
        h.world_peds()
            .iter()
            .all(|p| p.holder.is_some_and(|id| id != holder))
            && clients.iter().all(|c| street.visible(c))
    });
    street.check(&h);
    println!("STEP holder transfer survivors={}", clients.len());
    let late = Client::connect(&srv.addr.to_string(), "late", Identity::generate().unwrap()).unwrap();
    until("admitted after holder transfer", || late.joined());
    clients.push(late);
    until("survivors and late joiner agree with new owners", || {
        clients.iter().all(|c| street.visible(c)) && street.converged(&h, &clients)
    });
    println!("STEP ownership verified viewers={} late_join=1", clients.len());
    h.set_zone_ambient(0, false);
    until("quiet zone clears auto crews", || {
        h.world_peds().is_empty() && h.world_cars().is_empty()
    });
    until("all old replicas removed", || street.gone(&clients));
    h.set_zone_ambient(0, true);
    let cold = Street::capture(&h, 2);
    until("restarted population", || {
        clients.iter().all(|c| cold.visible(c))
    });
    println!("STEP restarted viewers={} cars=2 walkers=2", clients.len());
    let start = Instant::now();
    h.set_world(|w| w.ambient = false);
    until("ambient off clears simulation", || {
        h.world_peds().is_empty() && h.world_cars().is_empty()
    });
    until("all restarted replicas removed", || cold.gone(&clients));
    println!("STEP ambient_off_ms={}", start.elapsed().as_millis());
}

#[test]
#[ignore = "local seedless street discovery with matching routes"]
fn learned_streets() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let srv = rt
        .block_on(server::start(
            server::ServerOptions {
                bind: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                ..Default::default()
            },
            |_| {},
        ))
        .unwrap();
    let h = srv.handle();
    assert!(Director::from_json("[]", 1, 1).is_err());
    assert!(h.install_population(Director::with_discovery("[]", 1, 1, true).unwrap()));
    let clients: Vec<_> = (0..4)
        .map(|i| {
            Client::connect(
                &srv.addr.to_string(),
                &format!("p{i}"),
                Identity::generate().unwrap(),
            )
            .unwrap()
        })
        .collect();
    until("joined", || clients.iter().all(Client::joined));
    for c in &clients {
        c.emit(READY, vec![]);
    }
    let drive = |seq: u32, second: bool| {
        for (i, c) in clients.iter().enumerate() {
            let road = i < 2;
            let speed = if road { 8. } else { 2. };
            let moving = second || i % 2 == 0;
            let veh = road && moving;
            let y = if moving {
                4. + speed * (seq % 1000) as f32 / 20.
            } else {
                -48.
            };
            c.send_state(PlayerState {
                seq,
                time: seq * 50,
                health: 200,
                pos: [if road { 8. } else { 48. }, y, 3.],
                heading: 0.,
                velocity: [0., if moving { speed } else { 0. }, 0.],
                vehicle: if veh { 0x53a3f4ae497e0c3b } else { 0 },
                seat: if veh { -1 } else { larp_net::NO_SEAT },
                flags: if veh {
                    flags::DRIVER | flags::IN_VEHICLE
                } else if moving {
                    flags::WALKING
                } else {
                    0
                },
                ..Default::default()
            });
        }
        thread::sleep(Duration::from_millis(50));
    };
    for seq in 1..90 {
        drive(seq, false);
    }
    assert!(h.world_peds().is_empty() && h.world_cars().is_empty());
    for seq in 1001..1100 {
        drive(seq, true);
    }
    for c in &clients {
        c.send_state(PlayerState {
            seq: 1101,
            time: 55050,
            pos: [24., -46., 3.],
            health: 200,
            ..Default::default()
        });
    }
    let street = Street::capture(&h, 1);
    until("all see the learned car and both NPCs", || {
        street.converged(&h, &clients)
    });
    println!(
        "STEP no seeds, 1 unconfirmed route per kind -> 0, matching routes -> 1 car, 1 driver, 1 walker, 4 replicas"
    );
}
