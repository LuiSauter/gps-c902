//! Typed command builder: exact device text for every command and argument validation.

use std::net::Ipv4Addr;

use gt06::{AlarmMode, Command, CommandError, Hemisphere, ParamKey, PowerAlarm};

fn text(c: Command) -> String {
    c.to_text().unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn configuration_and_query_commands() {
    assert_eq!(
        text(Command::Apn {
            apn: "internet.tigo.bo".into()
        }),
        "APN,internet.tigo.bo,,#"
    );
    assert_eq!(
        text(Command::ServerDomain {
            domain: "gps.nextlogsrl.com".into(),
            port: 5023
        }),
        "SERVER,1,gps.nextlogsrl.com,5023,0#"
    );
    assert_eq!(
        text(Command::ServerIp {
            ip: Ipv4Addr::new(200, 87, 1, 10),
            port: 5023
        }),
        "SERVER,0,200.87.1.10,5023,0#"
    );
    assert_eq!(text(Command::QueryServer), "SERVER#");
    assert_eq!(text(Command::Status), "STATUS#");
    assert_eq!(text(Command::Version), "VERSION#");
    assert_eq!(text(Command::Param), "PARAM#");
    assert_eq!(text(Command::Where), "WHERE#");
    assert_eq!(text(Command::Reset), "RESET#");
}

#[test]
fn engine_cut_and_position_commands() {
    assert_eq!(text(Command::Relay { on: true }), "RELAY,1#");
    assert_eq!(text(Command::Relay { on: false }), "RELAY,0#");
    assert_eq!(
        text(Command::FuelCut {
            password: "000000".into()
        }),
        "DYD,000000#"
    );
    assert_eq!(
        text(Command::FuelRestore {
            password: "123456".into()
        }),
        "HFYD,123456#"
    );
    assert_eq!(
        text(Command::PositionQuery {
            password: "000000".into()
        }),
        "DWXX,000000#"
    );
}

#[test]
fn center_numbers() {
    assert_eq!(
        text(Command::CenterAdd {
            numbers: vec!["+59171234567".into()]
        }),
        "CENTER,A,+59171234567#"
    );
    assert_eq!(
        text(Command::CenterAdd {
            numbers: vec!["71234567".into(), "72345678".into(), "73456789".into()]
        }),
        "CENTER,A,71234567,72345678,73456789#"
    );
    assert_eq!(text(Command::CenterDelete), "CENTER,D#");
    assert_eq!(text(Command::CenterQuery), "CENTER#");
    assert!(matches!(
        Command::CenterAdd { numbers: vec![] }.to_text(),
        Err(CommandError::Count { .. })
    ));
    assert!(matches!(
        Command::CenterAdd {
            numbers: vec!["1".into(), "2".into(), "3".into(), "4".into()]
        }
        .to_text(),
        Err(CommandError::Count { .. })
    ));
    assert!(matches!(
        Command::CenterAdd {
            numbers: vec!["7123a567".into()]
        }
        .to_text(),
        Err(CommandError::Invalid { .. })
    ));
}

#[test]
fn timer_ranges() {
    assert_eq!(
        text(Command::Timer {
            acc_on_secs: 10,
            acc_off_secs: 1800
        }),
        "TIMER,10,1800#"
    );
    assert_eq!(
        text(Command::Timer {
            acc_on_secs: 5,
            acc_off_secs: 5
        }),
        "TIMER,5,5#"
    );
    for (on, off) in [(4, 10), (61, 10), (10, 4), (10, 1801)] {
        assert!(
            matches!(
                Command::Timer {
                    acc_on_secs: on,
                    acc_off_secs: off
                }
                .to_text(),
                Err(CommandError::OutOfRange { .. })
            ),
            "{on},{off}"
        );
    }
}

#[test]
fn alarm_toggles() {
    assert_eq!(
        text(Command::VibrationAlarm(Some(AlarmMode::Gprs))),
        "SENALM,ON,0#"
    );
    assert_eq!(text(Command::VibrationAlarm(None)), "SENALM,OFF#");
    assert_eq!(
        text(Command::PowerAlarm(Some(PowerAlarm {
            mode: AlarmMode::GprsSms,
            detect_secs: 5,
            min_charge_secs: 300
        }))),
        "POWERALM,ON,1,5,300#"
    );
    assert_eq!(text(Command::PowerAlarm(None)), "POWERALM,OFF#");
    assert!(matches!(
        Command::PowerAlarm(Some(PowerAlarm {
            mode: AlarmMode::Gprs,
            detect_secs: 5,
            min_charge_secs: 3601
        }))
        .to_text(),
        Err(CommandError::OutOfRange { .. })
    ));
    assert_eq!(
        text(Command::AccOnAlarm(Some(AlarmMode::GprsSmsCall))),
        "ACCALM,ON,2#"
    );
    assert_eq!(text(Command::AccOnAlarm(None)), "ACCALM,OFF#");
    assert_eq!(
        text(Command::AccOffAlarm(Some(AlarmMode::Gprs))),
        "ACCOFFALM,ON,0#"
    );
    assert_eq!(text(Command::AccOffAlarm(None)), "ACCOFFALM,OFF#");
    assert_eq!(
        text(Command::SosAlarm(Some(AlarmMode::GprsSmsCall))),
        "SOSALM,ON,2#"
    );
    assert_eq!(text(Command::SosAlarm(None)), "SOSALM,OFF#");
}

#[test]
fn timezone_jammer_and_listening() {
    assert_eq!(
        text(Command::Gmt {
            hemisphere: Hemisphere::West,
            hours: 4,
            minutes: 0
        }),
        "GMT,W,4,0#"
    );
    assert_eq!(
        text(Command::Gmt {
            hemisphere: Hemisphere::East,
            hours: 5,
            minutes: 30
        }),
        "GMT,E,5,30#"
    );
    assert!(matches!(
        Command::Gmt {
            hemisphere: Hemisphere::West,
            hours: 13,
            minutes: 0
        }
        .to_text(),
        Err(CommandError::OutOfRange { .. })
    ));
    assert!(matches!(
        Command::Gmt {
            hemisphere: Hemisphere::West,
            hours: 4,
            minutes: 20
        }
        .to_text(),
        Err(CommandError::Invalid { .. })
    ));
    assert_eq!(text(Command::Jammer { on: true }), "JAMMER,ON#");
    assert_eq!(text(Command::Jammer { on: false }), "JAMMER,OFF#");
    assert_eq!(text(Command::Monitor), "monitor#");
    assert_eq!(text(Command::Tracker), "tracker#");
}

#[test]
fn raw_command_passes_through() {
    assert_eq!(text(Command::Raw("GPRSON,1#".into())), "GPRSON,1#");
    assert!(Command::Raw(String::new()).to_text().is_err());
    assert!(Command::Raw("BAD\u{7}#".into()).to_text().is_err());
    assert!(Command::Raw("X".repeat(300)).to_text().is_err());
}

#[test]
fn injection_of_separators_is_rejected() {
    let bad_args = [
        Command::Apn {
            apn: "internet,1".into(),
        },
        Command::Apn {
            apn: "internet#RESET".into(),
        },
        Command::ServerDomain {
            domain: "evil.com,6000#".into(),
            port: 5023,
        },
        Command::FuelCut {
            password: "000000#RESET".into(),
        },
        Command::FuelRestore {
            password: "00,00".into(),
        },
        Command::PositionQuery {
            password: String::new(),
        },
        Command::CenterAdd {
            numbers: vec!["7123#".into()],
        },
    ];
    for cmd in bad_args {
        let r = cmd.to_text();
        assert!(
            matches!(r, Err(CommandError::Invalid { .. })),
            "{cmd:?} → {r:?}"
        );
    }
    assert!(matches!(
        Command::ServerDomain {
            domain: "gps.nextlogsrl.com".into(),
            port: 0
        }
        .to_text(),
        Err(CommandError::OutOfRange { .. })
    ));
}

#[test]
fn param_keys_render() {
    assert_eq!(ParamKey::Gt06Sel.as_str(), "GT06SEL");
    assert_eq!(ParamKey::Gt06Iccid.as_str(), "GT06ICCID");
    assert_eq!(ParamKey::Gt06IexVol.as_str(), "GT06IEXVOL");
    assert_eq!(ParamKey::Gt06Meter.as_str(), "GT06METER");
}
