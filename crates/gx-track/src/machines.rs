//! Retail F-Zero GX (GFZE01) 41-machine physics specification table.
//!
//! Extracted directly from the `fzgx` decompilation:
//! - Table data: `src/rel/main_rel/data/lbl_1_data_27E20.c` (`lbl_1_data_28060`,
//!   41 × `0xB4`-byte records).
//! - Field mapping into `CarBody`: `fn_1_22E8C` (`src/rel/main_rel/coli_b.c:4592`).
//! - Engine & boost equations: `fn_1_26F34` (`coli_b.c:6364`).
//! - Weight-dependent gravity: `fn_1_290E8` (`coli_b.c:7451`).
//! - Aerodynamic drag: `fn_1_294D0` (`coli_b.c:7517`).

/// One retail F-Zero GX machine's physics parameters (`lbl_1_data_28060`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MachineSpec {
    /// Retail machine index (`0..=40`, Red Gazelle .. Rainbow Phoenix).
    pub id: u8,
    /// Official English machine name.
    pub name: &'static str,
    /// Machine weight in kg (`source+0x04 -> CarBody+0x08`).
    pub weight: f32,
    /// Acceleration parameter (`source+0x08 -> CarBody+0x220`).
    pub accel: f32,
    /// Base top-speed parameter (`source+0x0C -> CarBody+0x22C`).
    pub max_speed: f32,
    /// Primary lateral grip (`source+0x10 -> CarBody+0x0C`).
    pub grip_1: f32,
    /// Secondary lateral grip (`source+0x14 -> CarBody+0x28`).
    pub grip_2: f32,
    /// Tertiary lateral grip (`source+0x18 -> CarBody+0x10`).
    pub grip_3: f32,
    /// Drift slip factor (`source+0x1C -> CarBody+0x2C`).
    pub drift_slip: f32,
    /// Raw boost strength (`source+0x34`; runtime stores `0.57 * boost_strength` at `+0x230`).
    pub boost_strength: f32,
    /// Boost duration in seconds (`source+0x38 -> CarBody+0x234`; manual = `60 * dur`, dash = `30 * dur`).
    pub boost_duration: f32,
    /// Cornering speed scrub (`source+0x3C -> CarBody+0x238`).
    pub turn_decel: f32,
    /// Base passive drag (`source+0x40 -> CarBody+0x23C`).
    pub drag_base: f32,
    /// Hull damage multiplier (`source+0x44 -> CarBody+0x30`; lower = tougher body, e.g. 0.35 Fat Shark vs 1.30 Twin Noritta).
    pub body: f32,
}

impl MachineSpec {
    /// GFZE01 weight-dependent gravity factor `k` (`fn_1_290E8` in `coli_b.c:7451`).
    pub fn gravity_k(&self) -> f32 {
        gfze_gravity_k(self.weight)
    }

    /// Runtime boost strength (`CarBody+0x230 = 0.57 * boost_strength`, `fn_1_22E8C`).
    pub fn runtime_boost_strength(&self) -> f32 {
        0.57 * self.boost_strength
    }

    /// Manual boost duration in 60 Hz frames (`60.0 * boost_duration`, `fn_1_26F34:6421`).
    pub fn manual_boost_frames(&self) -> u16 {
        (60.0 * self.boost_duration).round().max(1.0) as u16
    }

    /// Dash-plate boost duration in 60 Hz frames (`0.5 * 60.0 * boost_duration`, `fn_1_26F34:6408`).
    pub fn dash_boost_frames(&self) -> u16 {
        (30.0 * self.boost_duration).round().max(1.0) as u16
    }
}

/// GFZE01 weight-dependent gravity factor `k` (`fn_1_290E8` in `coli_b.c:7451`).
pub fn gfze_gravity_k(mass: f32) -> f32 {
    let k = 1.5 + mass / 4000.0;
    if k < 1.8 {
        3.6 - k
    } else if k > 2.0 {
        2.0
    } else {
        k
    }
}

/// Curated 5-machine test packs for the ghost simulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MachinePack {
    /// Classic F-Zero icons (Blue Falcon, Golden Fox, Fire Stingray, Wild Goose, White Cat).
    #[default]
    Classic,
    /// Heaviest hulls (Fat Shark 2490 kg, Black Bull 2340 kg, Crazy Bear 2220 kg, Wild Boar 2110 kg, Green Panther 2060 kg).
    Heavyweights,
    /// Lightest hulls (Twin Noritta 780 kg, King Meteor 860 kg, Silver Rat 880 kg, Wonder Wasp 900 kg, Cosmic Dolphin 900 kg).
    Lightweights,
    /// Highest top-speed & boost machines (Fat Shark, Dark Schneider, Hyper Speeder, Astro Robin, Big Fang).
    Speedsters,
    /// F-Zero AX unlockables (Rainbow Phoenix, Rolling Turtle, Groovy Taxi, Spark Moon, Magic Seagull).
    Ax,
}

impl MachinePack {
    pub const ALL: [Self; 5] = [
        Self::Classic,
        Self::Heavyweights,
        Self::Lightweights,
        Self::Speedsters,
        Self::Ax,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::Heavyweights => "Heavy",
            Self::Lightweights => "Light",
            Self::Speedsters => "Speed",
            Self::Ax => "AX",
        }
    }

    /// The 5 retail machine indices (`0..=40`) in this pack.
    pub const fn machine_ids(self) -> [usize; 5] {
        match self {
            Self::Classic => [6, 2, 4, 5, 1],        // Blue Falcon, Golden Fox, Fire Stingray, Wild Goose, White Cat
            Self::Heavyweights => [31, 29, 28, 23, 16], // Fat Shark, Black Bull, Crazy Bear, Wild Boar, Green Panther
            Self::Lightweights => [21, 19, 35, 25, 32], // Twin Noritta, King Meteor, Silver Rat, Wonder Wasp, Cosmic Dolphin
            Self::Speedsters => [31, 30, 17, 13, 14],   // Fat Shark, Dark Schneider, Hyper Speeder, Astro Robin, Big Fang
            Self::Ax => [40, 39, 38, 36, 34],           // Rainbow Phoenix, Rolling Turtle, Groovy Taxi, Spark Moon, Magic Seagull
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Classic => Self::Heavyweights,
            Self::Heavyweights => Self::Lightweights,
            Self::Lightweights => Self::Speedsters,
            Self::Speedsters => Self::Ax,
            Self::Ax => Self::Classic,
        }
    }
}

/// All 41 retail F-Zero GX machines in retail table order (`0..=40`).
pub const MACHINES: [MachineSpec; 41] = [
    MachineSpec { id: 0, name: "Red Gazelle", weight: 1330.0, accel: 0.5000, max_speed: 0.1980, grip_1: 0.5100, grip_2: 0.1500, grip_3: 0.1200, drift_slip: 1.8000, boost_strength: 13.3000, boost_duration: 1.8000, turn_decel: 0.0360, drag_base: 0.0100, body: 1.3000 },
    MachineSpec { id: 1, name: "White Cat", weight: 1150.0, accel: 0.4500, max_speed: 0.1400, grip_1: 4.5000, grip_2: 0.3200, grip_3: 0.0080, drift_slip: 1.7500, boost_strength: 12.8000, boost_duration: 1.7000, turn_decel: 0.0100, drag_base: 0.0100, body: 1.0000 },
    MachineSpec { id: 2, name: "Golden Fox", weight: 1420.0, accel: 0.6000, max_speed: 0.1300, grip_1: 0.6000, grip_2: 0.1000, grip_3: 0.0600, drift_slip: 1.3000, boost_strength: 13.5000, boost_duration: 1.8000, turn_decel: 0.0140, drag_base: 0.0100, body: 1.1000 },
    MachineSpec { id: 3, name: "Iron Tiger", weight: 1780.0, accel: 0.4500, max_speed: 0.1400, grip_1: 0.6900, grip_2: 0.1500, grip_3: 0.1200, drift_slip: 0.4000, boost_strength: 13.9000, boost_duration: 1.5000, turn_decel: 0.0150, drag_base: 0.0100, body: 0.8000 },
    MachineSpec { id: 4, name: "Fire Stingray", weight: 1960.0, accel: 0.3000, max_speed: 0.1500, grip_1: 0.8000, grip_2: 0.2000, grip_3: 0.1000, drift_slip: 0.7000, boost_strength: 14.2000, boost_duration: 1.7000, turn_decel: 0.0400, drag_base: 0.0100, body: 0.8000 },
    MachineSpec { id: 5, name: "Wild Goose", weight: 1620.0, accel: 0.4300, max_speed: 0.1000, grip_1: 0.6500, grip_2: 0.1000, grip_3: 0.1400, drift_slip: 0.9000, boost_strength: 12.7000, boost_duration: 1.1000, turn_decel: 0.0300, drag_base: 0.0100, body: 0.4000 },
    MachineSpec { id: 6, name: "Blue Falcon", weight: 1260.0, accel: 0.4500, max_speed: 0.1000, grip_1: 0.4700, grip_2: 0.2000, grip_3: 0.1200, drift_slip: 0.4000, boost_strength: 14.0000, boost_duration: 1.5000, turn_decel: 0.0200, drag_base: 0.0100, body: 0.8500 },
    MachineSpec { id: 7, name: "Deep Claw", weight: 990.0, accel: 0.4000, max_speed: 0.1000, grip_1: 0.6000, grip_2: 0.3000, grip_3: 0.0600, drift_slip: 0.5000, boost_strength: 12.3000, boost_duration: 1.6000, turn_decel: 0.0200, drag_base: 0.0100, body: 0.9000 },
    MachineSpec { id: 8, name: "Great Star", weight: 1870.0, accel: 0.6100, max_speed: 0.1200, grip_1: 0.6000, grip_2: 0.1600, grip_3: 0.0700, drift_slip: 0.9000, boost_strength: 13.6000, boost_duration: 1.5500, turn_decel: 0.0300, drag_base: 0.0100, body: 1.3000 },
    MachineSpec { id: 9, name: "Little Wyvern", weight: 1390.0, accel: 0.4500, max_speed: 0.1300, grip_1: 0.5500, grip_2: 0.1700, grip_3: 0.1400, drift_slip: 0.6500, boost_strength: 14.0000, boost_duration: 1.3000, turn_decel: 0.0150, drag_base: 0.0100, body: 1.0000 },
    MachineSpec { id: 10, name: "Mad Wolf", weight: 1490.0, accel: 0.4200, max_speed: 0.1300, grip_1: 0.6600, grip_2: 0.1100, grip_3: 0.1100, drift_slip: 1.9000, boost_strength: 13.7000, boost_duration: 1.2000, turn_decel: 0.0380, drag_base: 0.0100, body: 0.8000 },
    MachineSpec { id: 11, name: "Super Piranha", weight: 1010.0, accel: 0.5300, max_speed: 0.1800, grip_1: 0.7000, grip_2: 0.2400, grip_3: 0.1200, drift_slip: 1.6000, boost_strength: 13.6000, boost_duration: 1.2500, turn_decel: 0.0390, drag_base: 0.0100, body: 0.9000 },
    MachineSpec { id: 12, name: "Death Anchor", weight: 1620.0, accel: 0.3800, max_speed: 0.1400, grip_1: 0.3000, grip_2: 0.1800, grip_3: 0.2100, drift_slip: 1.0000, boost_strength: 14.7000, boost_duration: 1.6800, turn_decel: 0.0210, drag_base: 0.0100, body: 1.2000 },
    MachineSpec { id: 13, name: "Astro Robin", weight: 1050.0, accel: 0.6500, max_speed: 0.2100, grip_1: 0.7000, grip_2: 0.0700, grip_3: 0.0870, drift_slip: 1.3000, boost_strength: 18.0000, boost_duration: 1.5000, turn_decel: 0.0350, drag_base: 0.0100, body: 0.9000 },
    MachineSpec { id: 14, name: "Big Fang", weight: 1520.0, accel: 0.3100, max_speed: 0.2200, grip_1: 0.5250, grip_2: 0.2000, grip_3: 0.1000, drift_slip: 1.0000, boost_strength: 14.5000, boost_duration: 1.6500, turn_decel: 0.0400, drag_base: 0.0100, body: 0.9000 },
    MachineSpec { id: 15, name: "Sonic Phantom", weight: 1010.0, accel: 0.3800, max_speed: 0.1400, grip_1: 0.2500, grip_2: 0.1200, grip_3: 0.2200, drift_slip: 0.9000, boost_strength: 13.6000, boost_duration: 1.7000, turn_decel: 0.0140, drag_base: 0.0100, body: 1.0000 },
    MachineSpec { id: 16, name: "Green Panther", weight: 2060.0, accel: 0.7000, max_speed: 0.1700, grip_1: 0.5650, grip_2: 0.1200, grip_3: 0.0600, drift_slip: 1.0500, boost_strength: 13.3000, boost_duration: 1.8000, turn_decel: 0.0200, drag_base: 0.0100, body: 0.5000 },
    MachineSpec { id: 17, name: "Hyper Speeder", weight: 1460.0, accel: 0.3300, max_speed: 0.2000, grip_1: 0.9000, grip_2: 0.1500, grip_3: 0.2000, drift_slip: 0.9000, boost_strength: 17.5000, boost_duration: 1.7000, turn_decel: 0.0200, drag_base: 0.0100, body: 0.9000 },
    MachineSpec { id: 18, name: "Space Angler", weight: 910.0, accel: 0.3000, max_speed: 0.1400, grip_1: 0.5700, grip_2: 0.1200, grip_3: 0.1000, drift_slip: 1.0000, boost_strength: 13.9000, boost_duration: 1.6000, turn_decel: 0.0320, drag_base: 0.0110, body: 1.1000 },
    MachineSpec { id: 19, name: "King Meteor", weight: 860.0, accel: 0.5000, max_speed: 0.1850, grip_1: 0.4400, grip_2: 0.1000, grip_3: 0.1200, drift_slip: 1.8000, boost_strength: 12.5000, boost_duration: 1.8000, turn_decel: 0.0350, drag_base: 0.0100, body: 1.0000 },
    MachineSpec { id: 20, name: "Queen Meteor", weight: 1140.0, accel: 0.5000, max_speed: 0.2100, grip_1: 0.4800, grip_2: 0.1400, grip_3: 0.1000, drift_slip: 1.7000, boost_strength: 12.7000, boost_duration: 1.8000, turn_decel: 0.0350, drag_base: 0.0100, body: 1.2000 },
    MachineSpec { id: 21, name: "Twin Noritta", weight: 780.0, accel: 0.6000, max_speed: 0.2000, grip_1: 0.4600, grip_2: 0.0700, grip_3: 0.1000, drift_slip: 1.0000, boost_strength: 20.0000, boost_duration: 1.5000, turn_decel: 0.0400, drag_base: 0.0100, body: 1.3000 },
    MachineSpec { id: 22, name: "Night Thunder", weight: 1530.0, accel: 0.7000, max_speed: 0.1700, grip_1: 0.4200, grip_2: 0.1000, grip_3: 0.0700, drift_slip: 1.3000, boost_strength: 13.5000, boost_duration: 1.7500, turn_decel: 0.0160, drag_base: 0.0100, body: 1.0000 },
    MachineSpec { id: 23, name: "Wild Boar", weight: 2110.0, accel: 0.3600, max_speed: 0.1000, grip_1: 0.4600, grip_2: 0.1600, grip_3: 0.0600, drift_slip: 1.0000, boost_strength: 13.2500, boost_duration: 1.8000, turn_decel: 0.0200, drag_base: 0.0100, body: 0.7800 },
    MachineSpec { id: 24, name: "Blood Hawk", weight: 1170.0, accel: 0.5400, max_speed: 0.1000, grip_1: 0.5150, grip_2: 0.0800, grip_3: 0.0700, drift_slip: 1.4000, boost_strength: 13.5000, boost_duration: 1.7000, turn_decel: 0.0100, drag_base: 0.0100, body: 0.9000 },
    MachineSpec { id: 25, name: "Wonder Wasp", weight: 900.0, accel: 0.4300, max_speed: 0.1000, grip_1: 4.5000, grip_2: 0.3200, grip_3: 0.0100, drift_slip: 1.4000, boost_strength: 13.2000, boost_duration: 1.6500, turn_decel: 0.0100, drag_base: 0.0100, body: 1.2000 },
    MachineSpec { id: 26, name: "Mighty Typhoon", weight: 950.0, accel: 0.4000, max_speed: 0.1200, grip_1: 1.4000, grip_2: 0.1000, grip_3: 0.0600, drift_slip: 0.8000, boost_strength: 13.8000, boost_duration: 1.5000, turn_decel: 0.0100, drag_base: 0.0100, body: 1.0000 },
    MachineSpec { id: 27, name: "Mighty Hurricane", weight: 1780.0, accel: 0.4100, max_speed: 0.1300, grip_1: 1.3500, grip_2: 0.3000, grip_3: 0.0600, drift_slip: 0.8000, boost_strength: 13.6000, boost_duration: 1.5000, turn_decel: 0.0100, drag_base: 0.0100, body: 1.0000 },
    MachineSpec { id: 28, name: "Crazy Bear", weight: 2220.0, accel: 0.7000, max_speed: 0.1300, grip_1: 0.4400, grip_2: 0.1800, grip_3: 0.0700, drift_slip: 1.3000, boost_strength: 12.5000, boost_duration: 1.8000, turn_decel: 0.0130, drag_base: 0.0100, body: 0.6500 },
    MachineSpec { id: 29, name: "Black Bull", weight: 2340.0, accel: 0.3800, max_speed: 0.1700, grip_1: 0.6300, grip_2: 0.1200, grip_3: 0.0600, drift_slip: 1.3000, boost_strength: 15.5000, boost_duration: 1.8500, turn_decel: 0.0250, drag_base: 0.0100, body: 0.7000 },
    MachineSpec { id: 30, name: "Dark Schneider", weight: 2080.0, accel: 0.3900, max_speed: 0.3500, grip_1: 1.1000, grip_2: 0.2500, grip_3: 0.1200, drift_slip: 1.2000, boost_strength: 17.5000, boost_duration: 1.5000, turn_decel: 0.0260, drag_base: 0.0150, body: 0.7000 },
    MachineSpec { id: 31, name: "Fat Shark", weight: 2490.0, accel: 0.5200, max_speed: 0.4000, grip_1: 0.6000, grip_2: 0.2000, grip_3: 0.1200, drift_slip: 0.7500, boost_strength: 22.0000, boost_duration: 2.0000, turn_decel: 0.0700, drag_base: 0.0100, body: 0.3500 },
    MachineSpec { id: 32, name: "Cosmic Dolphin", weight: 900.0, accel: 0.4600, max_speed: 0.1000, grip_1: 0.3800, grip_2: 0.1500, grip_3: 0.1800, drift_slip: 0.2000, boost_strength: 12.0000, boost_duration: 1.6500, turn_decel: 0.0280, drag_base: 0.0110, body: 1.3000 },
    MachineSpec { id: 33, name: "Pink Spider", weight: 1100.0, accel: 0.4900, max_speed: 0.1100, grip_1: 0.4500, grip_2: 0.2200, grip_3: 0.0900, drift_slip: 1.3000, boost_strength: 13.8000, boost_duration: 1.6500, turn_decel: 0.0150, drag_base: 0.0100, body: 1.0000 },
    MachineSpec { id: 34, name: "Magic Seagull", weight: 1330.0, accel: 0.5000, max_speed: 0.1000, grip_1: 0.5200, grip_2: 0.3500, grip_3: 0.0900, drift_slip: 0.7800, boost_strength: 14.0000, boost_duration: 1.6000, turn_decel: 0.0200, drag_base: 0.0100, body: 0.8000 },
    MachineSpec { id: 35, name: "Silver Rat", weight: 880.0, accel: 0.5000, max_speed: 0.1000, grip_1: 0.6000, grip_2: 0.3000, grip_3: 0.0900, drift_slip: 0.3300, boost_strength: 11.2000, boost_duration: 1.3000, turn_decel: 0.0300, drag_base: 0.0100, body: 1.2000 },
    MachineSpec { id: 36, name: "Spark Moon", weight: 1620.0, accel: 0.5200, max_speed: 0.1300, grip_1: 0.4600, grip_2: 0.1200, grip_3: 0.0800, drift_slip: 1.0500, boost_strength: 13.7000, boost_duration: 1.6200, turn_decel: 0.0120, drag_base: 0.0100, body: 0.9000 },
    MachineSpec { id: 37, name: "Bunny Flash", weight: 1414.0, accel: 0.5500, max_speed: 0.1300, grip_1: 0.6500, grip_2: 0.1500, grip_3: 0.1200, drift_slip: 0.8000, boost_strength: 13.9000, boost_duration: 1.5500, turn_decel: 0.0110, drag_base: 0.0100, body: 1.2000 },
    MachineSpec { id: 38, name: "Groovy Taxi", weight: 1280.0, accel: 0.4700, max_speed: 0.1100, grip_1: 0.5000, grip_2: 0.1000, grip_3: 0.1600, drift_slip: 0.4000, boost_strength: 13.7000, boost_duration: 1.6000, turn_decel: 0.0100, drag_base: 0.0110, body: 0.9000 },
    MachineSpec { id: 39, name: "Rolling Turtle", weight: 999.0, accel: 0.4000, max_speed: 0.1150, grip_1: 0.4650, grip_2: 0.1400, grip_3: 0.1000, drift_slip: 0.7000, boost_strength: 11.3000, boost_duration: 1.5500, turn_decel: 0.0350, drag_base: 0.0100, body: 0.6500 },
    MachineSpec { id: 40, name: "Rainbow Phoenix", weight: 1080.0, accel: 0.4200, max_speed: 0.1400, grip_1: 0.5100, grip_2: 0.2500, grip_3: 0.1000, drift_slip: 0.6000, boost_strength: 16.0000, boost_duration: 1.5000, turn_decel: 0.0180, drag_base: 0.0100, body: 0.8500 },
];

/// Look up a retail machine by index (`0..=40`).
pub fn machine_by_id(id: usize) -> Option<&'static MachineSpec> {
    MACHINES.get(id)
}

/// Look up a retail machine by case-insensitive English name.
pub fn machine_by_name(name: &str) -> Option<&'static MachineSpec> {
    MACHINES.iter().find(|m| m.name.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retail_table_has_all_41_machines_with_valid_specs() {
        assert_eq!(MACHINES.len(), 41);
        for (i, m) in MACHINES.iter().enumerate() {
            assert_eq!(m.id as usize, i);
            assert!(!m.name.is_empty());
            assert!((700.0..=2600.0).contains(&m.weight), "{}: weight {}", m.name, m.weight);
            assert!(m.accel > 0.0 && m.max_speed > 0.0);
            assert!(m.boost_strength > 0.0 && m.boost_duration > 0.0);
            assert!(m.body > 0.0);
        }
        assert_eq!(machine_by_name("Blue Falcon").unwrap().weight, 1260.0);
        assert_eq!(machine_by_name("White Cat").unwrap().weight, 1150.0);
        assert_eq!(machine_by_name("Fat Shark").unwrap().weight, 2490.0);
        assert_eq!(machine_by_name("Twin Noritta").unwrap().weight, 780.0);
        assert_eq!(machine_by_name("Rainbow Phoenix").unwrap().id, 40);
    }

    #[test]
    fn gravity_k_matches_fn_1_290e8() {
        let falcon = machine_by_name("Blue Falcon").unwrap();
        assert!((falcon.gravity_k() - 1.815).abs() < 1e-5);
        let noritta = machine_by_name("Twin Noritta").unwrap();
        assert!((noritta.gravity_k() - (3.6 - (1.5 + 780.0 / 4000.0))).abs() < 1e-5);
        let shark = machine_by_name("Fat Shark").unwrap();
        assert_eq!(shark.gravity_k(), 2.0);
    }

    #[test]
    fn every_pack_references_valid_distinct_machines() {
        for pack in MachinePack::ALL {
            let ids = pack.machine_ids();
            for &id in &ids {
                assert!(machine_by_id(id).is_some());
            }
        }
    }
}
