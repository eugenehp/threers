//! Round-trip time, smoothed, and the retransmission timeout that follows
//! from it.

use crate::Micros;

/// The estimator of RFC 6298, the one TCP uses.
///
/// It keeps a smoothed round-trip time and a smoothed deviation from it. The
/// first sample `r` sets them to `r` and `r / 2`; each later one moves the
/// deviation a quarter of the way to `|srtt - r|` and then the time an eighth
/// of the way to `r`. The timeout is the time plus four deviations: far
/// enough out that a packet which is merely late is rarely taken for lost.
///
/// A sample here runs from a packet being sent to the first packet that
/// acknowledges it being received, so it includes however long the peer
/// waited before its next flush. That is the right number for deciding when
/// to resend, and an overestimate of the network's own round trip by up to
/// one of the peer's flush intervals.
#[derive(Debug, Clone, Copy, Default)]
pub struct RttEstimator {
    /// Smoothed round trip and deviation, in microseconds.
    state: Option<(f64, f64)>,
}

impl RttEstimator {
    pub fn sample(&mut self, rtt: Micros) {
        let r = rtt as f64;
        self.state = Some(match self.state {
            None => (r, r / 2.0),
            Some((srtt, var)) => {
                let var = 0.75 * var + 0.25 * (srtt - r).abs();
                (0.875 * srtt + 0.125 * r, var)
            }
        });
    }

    /// The smoothed round trip, once there has been a sample.
    pub fn rtt(&self) -> Option<Micros> {
        self.state.map(|(srtt, _)| srtt.round() as Micros)
    }

    /// The smoothed deviation of samples from the round trip.
    pub fn deviation(&self) -> Option<Micros> {
        self.state.map(|(_, var)| var.round() as Micros)
    }

    /// How long to wait for an acknowledgement before sending again:
    /// `initial` until there is a sample, and always within `[min, max]`.
    pub fn rto(&self, initial: Micros, min: Micros, max: Micros) -> Micros {
        let rto = match self.state {
            None => initial,
            Some((srtt, var)) => (srtt + 4.0 * var).round() as Micros,
        };
        rto.max(min).min(max.max(min))
    }
}
