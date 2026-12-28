use std::collections::VecDeque;
use std::time::{Duration, SystemTime};

use super::epoch::{BrokerEpoch, OutputSeq, OutputSeqOverflow};

pub const DEFAULT_REPLAY_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const DEFAULT_REPLAY_MAX_AGE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReplayFrame {
    pub seq: OutputSeq,
    pub timestamp: SystemTime,
    pub payload: Vec<u8>,
}

impl ReplayFrame {
    pub fn new(seq: OutputSeq, timestamp: SystemTime, payload: Vec<u8>) -> Self {
        Self {
            seq,
            timestamp,
            payload,
        }
    }

    pub fn len(&self) -> usize {
        self.payload.len()
    }

    pub fn is_empty(&self) -> bool {
        self.payload.is_empty()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ResumeDecision {
    Replay {
        epoch: BrokerEpoch,
        ack_seq: OutputSeq,
        frames: Vec<ReplayFrame>,
    },
    AlreadyAtLatest {
        epoch: BrokerEpoch,
        latest_seq: OutputSeq,
    },
    ReplayGap {
        epoch: BrokerEpoch,
        requested_seq: OutputSeq,
        oldest_retained_seq: Option<OutputSeq>,
        latest_seq: OutputSeq,
    },
    WrongEpoch {
        requested_epoch: BrokerEpoch,
        current_epoch: BrokerEpoch,
    },
    FutureCursor {
        epoch: BrokerEpoch,
        requested_seq: OutputSeq,
        latest_seq: OutputSeq,
    },
}

#[derive(Clone, Debug)]
pub struct ReplayWindow {
    epoch: BrokerEpoch,
    max_bytes: usize,
    max_age: Duration,
    latest_seq: OutputSeq,
    latest_timestamp: Option<SystemTime>,
    total_bytes: usize,
    frames: VecDeque<ReplayFrame>,
    // Increasing timestamps, indexed by sequence into the contiguous frame suffix.
    age_candidates: VecDeque<OutputSeq>,
}

impl ReplayWindow {
    pub fn new(epoch: BrokerEpoch) -> Self {
        Self::with_limits(epoch, DEFAULT_REPLAY_MAX_BYTES, DEFAULT_REPLAY_MAX_AGE)
    }

    pub fn with_limits(epoch: BrokerEpoch, max_bytes: usize, max_age: Duration) -> Self {
        Self {
            epoch,
            max_bytes,
            max_age,
            latest_seq: OutputSeq::zero(),
            latest_timestamp: None,
            total_bytes: 0,
            frames: VecDeque::new(),
            age_candidates: VecDeque::new(),
        }
    }

    pub fn epoch(&self) -> BrokerEpoch {
        self.epoch
    }

    pub fn latest_seq(&self) -> OutputSeq {
        self.latest_seq
    }

    pub fn oldest_retained_seq(&self) -> Option<OutputSeq> {
        self.frames.front().map(|frame| frame.seq)
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn frames(&self) -> &VecDeque<ReplayFrame> {
        &self.frames
    }

    pub fn push(
        &mut self,
        timestamp: SystemTime,
        payload: impl Into<Vec<u8>>,
    ) -> Result<OutputSeq, OutputSeqOverflow> {
        let seq = self.latest_seq.allocate_next()?;
        let payload = payload.into();
        self.total_bytes = self.total_bytes.saturating_add(payload.len());
        // An older or equal timestamp later in the stream expires at least as
        // soon and forces eviction through itself, superseding earlier candidates.
        while self
            .age_candidates
            .back()
            .is_some_and(|&candidate| self.timestamp(candidate) >= timestamp)
        {
            self.age_candidates.pop_back();
        }
        self.age_candidates.push_back(seq);
        self.frames
            .push_back(ReplayFrame::new(seq, timestamp, payload));
        self.latest_timestamp = Some(match self.latest_timestamp {
            Some(latest) => latest.max(timestamp),
            None => timestamp,
        });
        self.enforce_limits();
        Ok(seq)
    }

    pub fn resume(&self, epoch: BrokerEpoch, ack_seq: OutputSeq) -> ResumeDecision {
        self.resume_limited(epoch, ack_seq, usize::MAX, usize::MAX)
    }

    /// Copy only one bounded batch. A frame too large for the caller's budget
    /// requires checkpoint recovery instead of an empty successful replay.
    pub fn resume_limited(
        &self,
        epoch: BrokerEpoch,
        ack_seq: OutputSeq,
        max_bytes: usize,
        max_frames: usize,
    ) -> ResumeDecision {
        if epoch != self.epoch {
            return ResumeDecision::WrongEpoch {
                requested_epoch: epoch,
                current_epoch: self.epoch,
            };
        }

        if ack_seq > self.latest_seq {
            return ResumeDecision::FutureCursor {
                epoch: self.epoch,
                requested_seq: ack_seq,
                latest_seq: self.latest_seq,
            };
        }

        if ack_seq == self.latest_seq {
            return ResumeDecision::AlreadyAtLatest {
                epoch: self.epoch,
                latest_seq: self.latest_seq,
            };
        }

        let Some(oldest_retained_seq) = self.oldest_retained_seq() else {
            return ResumeDecision::ReplayGap {
                epoch: self.epoch,
                requested_seq: ack_seq,
                oldest_retained_seq: None,
                latest_seq: self.latest_seq,
            };
        };

        let first_replayable_ack = oldest_retained_seq
            .get()
            .checked_sub(1)
            .map(OutputSeq::new)
            .unwrap_or(OutputSeq::zero());

        if ack_seq < first_replayable_ack {
            return ResumeDecision::ReplayGap {
                epoch: self.epoch,
                requested_seq: ack_seq,
                oldest_retained_seq: Some(oldest_retained_seq),
                latest_seq: self.latest_seq,
            };
        }

        let mut bytes = 0;
        let frames: Vec<_> = self
            .frames
            .iter()
            .filter(|frame| frame.seq > ack_seq)
            .take(max_frames)
            .take_while(|frame| {
                if frame.len() > max_bytes.saturating_sub(bytes) {
                    return false;
                }
                bytes += frame.len();
                true
            })
            .cloned()
            .collect();
        if frames.is_empty() {
            return ResumeDecision::ReplayGap {
                epoch: self.epoch,
                requested_seq: ack_seq,
                oldest_retained_seq: self.oldest_retained_seq(),
                latest_seq: self.latest_seq,
            };
        }
        ResumeDecision::Replay {
            epoch: self.epoch,
            ack_seq,
            frames,
        }
    }

    fn timestamp(&self, seq: OutputSeq) -> SystemTime {
        let index = seq.get() - self.frames[0].seq.get();
        self.frames[index as usize].timestamp
    }

    fn enforce_limits(&mut self) {
        while self.total_bytes > self.max_bytes {
            self.pop_oldest();
        }

        let Some(latest_timestamp) = self.latest_timestamp else {
            return;
        };

        while let Some(&seq) = self.age_candidates.front() {
            if !latest_timestamp
                .duration_since(self.timestamp(seq))
                .is_ok_and(|age| age > self.max_age)
            {
                break;
            }
            while self.age_candidates.front() == Some(&seq) {
                self.pop_oldest();
            }
        }
    }

    fn pop_oldest(&mut self) {
        if let Some(frame) = self.frames.pop_front() {
            if self.age_candidates.front() == Some(&frame.seq) {
                self.age_candidates.pop_front();
            }
            self.total_bytes = self.total_bytes.saturating_sub(frame.len());
        }
    }
}

#[cfg(test)]
mod bounded_batch_tests {
    use super::*;
    #[test]
    fn delayed_expiry_after_clock_regression_evicts_through_the_stale_frame() {
        let epoch = BrokerEpoch::from_bytes([3; 16]);
        let mut window = ReplayWindow::with_limits(epoch, 1024, Duration::from_secs(10));
        for t in [100, 95, 104, 105] {
            window
                .push(SystemTime::UNIX_EPOCH + Duration::from_secs(t), [t as u8])
                .unwrap();
        }
        assert_eq!(window.total_bytes(), 4); // Exactly ten seconds is retained.
        window
            .push(SystemTime::UNIX_EPOCH + Duration::from_secs(106), [106])
            .unwrap();
        assert_eq!(window.oldest_retained_seq(), Some(OutputSeq::new(3)));
        assert_eq!(window.total_bytes(), 3);
    }

    #[test]
    fn resume_batches_bound_both_bytes_and_frame_count_without_skipping() {
        let epoch = BrokerEpoch::from_bytes([3; 16]);
        let mut replay = ReplayWindow::new(epoch);
        for byte in b"ABCDE" {
            replay.push(SystemTime::now(), [*byte; 3]).unwrap();
        }
        let mut cursor = OutputSeq::zero();
        let mut bytes = Vec::new();
        while cursor < replay.latest_seq() {
            let ResumeDecision::Replay { frames, .. } = replay.resume_limited(epoch, cursor, 7, 2)
            else {
                panic!("retained cursor must replay");
            };
            assert!(frames.len() <= 2);
            assert!(frames.iter().map(|frame| frame.len()).sum::<usize>() <= 7);
            for frame in frames {
                cursor = frame.seq;
                bytes.extend(frame.payload);
            }
        }
        assert_eq!(bytes, b"AAABBBCCCDDDEEE");
        assert!(matches!(
            replay.resume_limited(epoch, OutputSeq::zero(), 2, 2),
            ResumeDecision::ReplayGap { .. }
        ));
        assert!(matches!(
            replay.resume_limited(epoch, OutputSeq::zero(), 7, 0),
            ResumeDecision::ReplayGap { .. }
        ));
    }
}
