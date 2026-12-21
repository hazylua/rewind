/// What went wrong between two neighbouring recorded frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Numbers `first..=last` never appear.
    Missing {
        first: u32,
        last: u32,
    },
    Repeated(u32),
    /// `found` came after a higher number, `after`.
    Backward {
        after: u32,
        found: u32,
    },
    /// The recorded frame at this position has no readable number.
    Unreadable {
        position: usize,
    },
}

/// Compares recorded frame numbers with an unbroken count and lists every
/// difference in order. An empty result means each number appears once.
pub fn faults(numbers: &[Option<u32>]) -> Vec<Fault> {
    let mut previous: Option<u32> = None;
    let mut faults = Vec::new();
    for (position, number) in numbers.iter().enumerate() {
        let Some(number) = *number else {
            faults.push(Fault::Unreadable { position });
            continue;
        };
        if let Some(previous) = previous {
            if number == previous {
                faults.push(Fault::Repeated(number));
            } else if number < previous {
                faults.push(Fault::Backward { after: previous, found: number });
            } else if number > previous + 1 {
                faults.push(Fault::Missing { first: previous + 1, last: number - 1 });
            }
        }
        previous = Some(number);
    }
    faults
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(numbers: &[u32]) -> Vec<Option<u32>> {
        numbers.iter().copied().map(Some).collect()
    }

    #[test]
    fn accepts_an_unbroken_count_from_any_start() {
        assert_eq!(faults(&[]), []);
        assert_eq!(faults(&read(&[41])), []);
        assert_eq!(faults(&read(&[41, 42, 43])), []);
    }

    #[test]
    fn reports_each_kind_of_fault() {
        assert_eq!(faults(&read(&[1, 2, 5])), [Fault::Missing { first: 3, last: 4 }]);
        assert_eq!(faults(&read(&[1, 1, 2])), [Fault::Repeated(1)]);
        assert_eq!(faults(&read(&[2, 1, 2])), [Fault::Backward { after: 2, found: 1 }]);
    }

    #[test]
    fn an_unreadable_frame_also_leaves_its_number_missing() {
        assert_eq!(
            faults(&[Some(1), None, Some(3)]),
            [Fault::Unreadable { position: 1 }, Fault::Missing { first: 2, last: 2 }]
        );
    }
}
