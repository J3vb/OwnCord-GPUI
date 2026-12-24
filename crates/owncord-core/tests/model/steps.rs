//! The steps of a run and how a run is drawn.

use proptest::prelude::*;
use proptest::strategy::Union;

/// One step. The numbers pick a conversation (`at`: one of the server, `w`:
/// an open one), a message (`which`: 0 is the newest) or a user (`by`) out
/// of those there are.
#[derive(Debug, Clone, Copy)]
pub enum Step {
    Change(Change),
    Net(Net),
    View(View),
    Act(Act),
}

/// What others do, or the viewer on another device.
#[derive(Debug, Clone, Copy)]
pub enum Change {
    Post {
        at: u8,
        by: u8,
        mention: bool,
    },
    PostMany {
        at: u8,
        n: u8,
    },
    Reply {
        at: u8,
        by: u8,
        to: u8,
    },
    Ask {
        at: u8,
    },
    Edit {
        at: u8,
        which: u8,
    },
    Delete {
        at: u8,
        which: u8,
        n: u8,
    },
    React {
        at: u8,
        which: u8,
        by: u8,
        emoji: u8,
        add: bool,
    },
    Pin {
        at: u8,
        which: u8,
        pinned: bool,
    },
    Vote {
        at: u8,
        which: u8,
        by: u8,
        answer: u8,
    },
    EndPoll {
        at: u8,
        which: u8,
    },
    StartThread {
        at: u8,
        which: u8,
    },
    EndThread {
        which: u8,
    },
    ReadElsewhere {
        at: u8,
    },
}

/// The network, and the server's own pace.
#[derive(Debug, Clone, Copy)]
pub enum Net {
    Swap,
    Dispatch(u8),
    Pump(u8),
    Deliver(u8),
    Read(u8),
    Flow,
    Serve(u8),
    Answer(u8),
    Fail(u8),
    Hints,
    CountMentions,
    Threads,
    Cut { read: bool },
    Forget,
    Wait(u16),
    Draw,
}

/// Where the viewer looks.
#[derive(Debug, Clone, Copy)]
pub enum View {
    Main(u8),
    Thread(Option<u8>),
    Dm(bool),
    Look { focused: bool },
    Bottom { main: bool, dm: bool, thread: bool },
    Older { w: u8 },
    Newer { w: u8 },
    Release { w: u8 },
    Present { w: u8 },
    Jump { w: u8, which: u8 },
    Seen { w: u8, which: u8 },
}

/// What the viewer does.
#[derive(Debug, Clone, Copy)]
pub enum Act {
    Send {
        w: u8,
        reply: Option<u8>,
    },
    Again,
    Discard,
    Edit {
        w: u8,
        which: u8,
    },
    Delete {
        w: u8,
        which: u8,
    },
    React {
        w: u8,
        which: u8,
        emoji: u8,
        add: bool,
    },
    Pin {
        w: u8,
        which: u8,
        pinned: bool,
    },
    Vote {
        w: u8,
        which: u8,
        answer: u8,
    },
    Unread {
        w: u8,
        which: u8,
    },
    MarkRead {
        at: u8,
    },
    Thread {
        which: u8,
    },
    EndThread {
        which: u8,
    },
    Follow {
        which: u8,
        on: bool,
    },
}

/// What a run may contain; each part adds a kind of trouble.
#[derive(Debug, Clone, Copy, Default)]
pub struct Parts {
    /// A second channel and a DM.
    pub channels: bool,
    pub paging: bool,
    pub sends: bool,
    /// Connections break.
    pub drops: bool,
    /// Reactions, pins, polls and answers.
    pub marks: bool,
    /// The viewer reads, looks away and marks as unread.
    pub reading: bool,
    pub threads: bool,
}

pub fn parts() -> impl Strategy<Value = Parts> {
    any::<[bool; 7]>().prop_map(|on| Parts {
        channels: on[0],
        paging: on[1],
        sends: on[2],
        drops: on[3],
        marks: on[4],
        reading: on[5],
        threads: on[6],
    })
}

/// Makes a step of three numbers and a switch.
type Make = fn(u8, u8, u8, bool) -> Step;

/// A kind of step: how often it comes, out of all of them.
type Kinds = Vec<(u32, Make)>;

pub fn steps(p: Parts, len: usize) -> impl Strategy<Value = Vec<Step>> {
    let kinds = [changes(p), marks(p), network(p), views(p), acts(p)];
    let numbers = any::<(u8, u8, u8, bool)>();
    let step = |(weight, make): (u32, Make)| {
        let step = numbers.prop_map(move |(a, b, c, on)| make(a, b, c, on));
        (weight, step)
    };
    let all: Vec<_> = kinds.into_iter().flatten().map(step).collect();
    proptest::collection::vec(Union::new_weighted(all), 1..len)
}

/// `n`, or in about two of three cases nothing.
fn seldom(n: u8, chance: u8) -> Option<u8> {
    (chance > 170).then_some(n)
}

fn changes(p: Parts) -> Kinds {
    use Change::*;
    let mut all: Kinds = vec![
        (6, |at, by, _, mention| {
            Step::Change(Post { at, by, mention })
        }),
        (2, |at, n, _, _| {
            Step::Change(PostMany { at, n: 3 + n % 11 })
        }),
        (2, |at, which, _, _| Step::Change(Edit { at, which })),
        (3, |at, which, n, _| {
            Step::Change(Delete {
                at,
                which,
                n: 1 + n % 3,
            })
        }),
    ];
    if p.threads {
        all.push((2, |at, which, _, _| Step::Change(StartThread { at, which })));
        all.push((1, |which, _, _, _| Step::Change(EndThread { which })));
    }
    if p.reading {
        all.push((1, |at, _, _, _| Step::Change(ReadElsewhere { at })));
    }
    all
}

fn marks(p: Parts) -> Kinds {
    if !p.marks {
        return Vec::new();
    }
    use Change::*;
    let mut all: Kinds = vec![
        (4, |at, which, n, add| {
            Step::Change(React {
                at,
                which,
                by: n / 3,
                emoji: n % 3,
                add,
            })
        }),
        (2, |at, which, _, pinned| {
            Step::Change(Pin { at, which, pinned })
        }),
        (1, |at, _, _, _| Step::Change(Ask { at })),
        (2, |at, which, n, _| {
            Step::Change(Vote {
                at,
                which,
                by: n / 3,
                answer: n % 3,
            })
        }),
        (1, |at, which, _, _| Step::Change(EndPoll { at, which })),
        (1, |at, by, to, _| Step::Change(Reply { at, by, to })),
    ];
    if p.sends {
        all.push((3, |w, which, emoji, add| {
            Step::Act(Act::React {
                w,
                which,
                emoji,
                add,
            })
        }));
        all.push((1, |w, which, _, pinned| {
            Step::Act(Act::Pin { w, which, pinned })
        }));
        all.push((2, |w, which, n, _| {
            Step::Act(Act::Vote {
                w,
                which,
                answer: n % 3,
            })
        }));
    }
    all
}

fn network(p: Parts) -> Kinds {
    use Net::*;
    const WAITS: [u16; 7] = [100, 600, 1200, 2500, 6000, 16_000, 31_000];
    let mut all: Kinds = vec![
        (1, |_, _, _, _| Step::Net(Swap)),
        (3, |n, _, _, _| Step::Net(Dispatch(1 + n % 3))),
        (3, |n, _, _, _| Step::Net(Pump(1 + n % 3))),
        (3, |n, _, _, _| Step::Net(Deliver(1 + n % 3))),
        (3, |n, _, _, _| Step::Net(Read(1 + n % 3))),
        (6, |_, _, _, _| Step::Net(Flow)),
        (4, |n, _, _, _| Step::Net(Serve(n))),
        (5, |n, _, _, _| Step::Net(Answer(n))),
        (1, |n, _, _, _| Step::Net(Fail(n))),
        (2, |_, _, _, _| Step::Net(Draw)),
        (2, |n, _, _, _| Step::Net(Wait(WAITS[usize::from(n) % 7]))),
    ];
    if p.channels {
        all.push((1, |_, _, _, _| Step::Net(Hints)));
        all.push((1, |_, _, _, _| Step::Net(CountMentions)));
    }
    if p.threads {
        all.push((2, |_, _, _, _| Step::Net(Threads)));
    }
    if p.drops {
        all.push((3, |_, _, _, read| Step::Net(Cut { read })));
        all.push((1, |_, _, _, _| Step::Net(Forget)));
    }
    all
}

fn views(p: Parts) -> Kinds {
    use View::*;
    let mut all: Kinds = Vec::new();
    if p.channels {
        all.push((4, |n, _, _, _| Step::View(Main(n))));
        all.push((2, |_, _, _, on| Step::View(Dm(on))));
    }
    if p.threads {
        all.push((4, |n, chance, _, _| {
            Step::View(Thread((chance < 205).then_some(n)))
        }));
    }
    if p.paging {
        all.push((4, |w, _, _, _| Step::View(Older { w })));
        all.push((2, |w, _, _, _| Step::View(Newer { w })));
        all.push((1, |w, _, _, _| Step::View(Release { w })));
        all.push((1, |w, _, _, _| Step::View(Present { w })));
        all.push((3, |w, which, _, _| Step::View(Jump { w, which })));
    }
    if p.reading {
        all.push((2, |_, _, _, focused| Step::View(Look { focused })));
        all.push((3, |dm, thread, _, main| {
            Step::View(Bottom {
                main,
                dm: dm % 2 == 1,
                thread: thread % 2 == 1,
            })
        }));
        all.push((2, |w, which, _, _| Step::View(Seen { w, which })));
    }
    all
}

fn acts(p: Parts) -> Kinds {
    use Act::*;
    let mut all: Kinds = Vec::new();
    if p.sends {
        all.push((4, |w, to, chance, _| {
            Step::Act(Send {
                w,
                reply: seldom(to, chance),
            })
        }));
        all.push((1, |_, _, _, _| Step::Act(Again)));
        all.push((1, |_, _, _, _| Step::Act(Discard)));
        all.push((1, |w, which, _, _| Step::Act(Edit { w, which })));
        all.push((1, |w, which, _, _| Step::Act(Delete { w, which })));
    }
    if p.reading {
        all.push((2, |w, which, _, _| Step::Act(Unread { w, which })));
        all.push((1, |at, _, _, _| Step::Act(MarkRead { at })));
    }
    if p.threads {
        all.push((1, |which, _, _, _| Step::Act(Thread { which })));
        all.push((1, |which, _, _, _| Step::Act(EndThread { which })));
        all.push((2, |which, _, _, on| Step::Act(Follow { which, on })));
    }
    all
}
