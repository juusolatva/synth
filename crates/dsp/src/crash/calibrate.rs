//! Sets the layers against each other on the first second of a hard hit.

use super::{Cymbal, SR, Stereo, Strike, add_scaled, bell, db, energy, noise, ring, stick};
use crate::noise::WhiteNoise;

/// The length the layers are calculated over to compare them.
const SPAN_S: f32 = 1.2;
const SEED: u32 = 0x77;
/// The contact and the knock against the noise over its first second, dB.
const CONTACT_DB: f32 = -4.0;
const KNOCK_DB: f32 = -2.0;
/// Bell power against all the rest, first 200 ms.
const BELL_RATIO: f32 = 0.165;

/// The layers mixed so far, and the mean power of the noise alone.
struct Mix {
    rest: Stereo,
    noise_power: f32,
}

impl Cymbal {
    pub(super) fn calibrate(&mut self) {
        let mut strike = Strike {
            level: 0.0,
            rng: WhiteNoise::new(SEED),
            frames: (SPAN_S * SR) as usize,
        };
        let mut mix = self.balance_wash(&mut strike);
        self.balance_stick(&mut mix, &mut strike);
        self.balance_bell(&mix.rest, &mut strike);
    }

    /// Ring against noise, band by band.
    fn balance_wash(&mut self, strike: &mut Strike) -> Mix {
        let bands = noise::bands(strike);
        let mut all = vec![[0.0; 2]; strike.frames];
        bands.iter().for_each(|b| add_scaled(&mut all, b, 1.0));
        let noise_power = energy(&all, 0.0, 1.0) / SR;
        let mut rest = vec![[0.0f32; 2]; strike.frames];
        for (g, band) in bands.iter().enumerate() {
            let group = &ring::RING_GROUPS[g];
            let ring = ring::render(&self.ring[g], group, strike);
            let e = energy(band, 0.15, 1.15);
            self.gains.ring[g] = (e * group.share / energy(&ring, 0.15, 1.15)).sqrt();
            self.gains.noise[g] = (1.0 - group.share).sqrt();
            let (ring_gain, noise_gain) = (self.gains.ring[g], self.gains.noise[g]);
            for ((o, r), n) in rest.iter_mut().zip(&ring).zip(band) {
                o[0] += ring_gain * r[0] + noise_gain * n[0];
                o[1] += ring_gain * r[1] + noise_gain * n[1];
            }
        }
        Mix { rest, noise_power }
    }

    fn balance_stick(&mut self, mix: &mut Mix, strike: &mut Strike) {
        let parts = stick::render(strike);
        let [contact, knock] = &parts;
        let gain =
            |level_db: f32, power: f32| (mix.noise_power * db(level_db).powi(2) / power).sqrt();
        self.gains.stick = [
            gain(CONTACT_DB, energy(contact, 0.0, 0.003) / (0.003 * SR)),
            gain(KNOCK_DB, energy(knock, 0.007, 0.022) / (0.015 * SR)),
        ];
        for (part, gain) in parts.iter().zip(self.gains.stick) {
            add_scaled(&mut mix.rest, part, gain);
        }
    }

    fn balance_bell(&mut self, rest: &[[f32; 2]], strike: &mut Strike) {
        let bell = bell::render(&self.bell, strike);
        self.gains.bell = (BELL_RATIO * energy(rest, 0.0, 0.2) / energy(&bell, 0.0, 0.2)).sqrt();
    }
}
