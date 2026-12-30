//! Differential state model: an ordinary dense list of owned rows plus history.
//! It needs neither column storage nor a slot-to-row index.
use pipit_ecs::{Entity, Table};

mod support;

type Row = (i32, i32);

#[derive(Default)]
struct Model {
    live: Vec<(Entity<Row>, Row)>,
    vacant: Vec<Entity<Row>>,
    stale: Vec<Entity<Row>>,
}

impl Model {
    fn step(&mut self, table: &mut Table<Row>, command: u32, serial: i32) {
        match command {
            0 => {
                let row = (serial, -serial);
                let id = table.spawn(row);
                let expected = match self.vacant.pop() {
                    Some(old) => (old.slot(), old.generation() + 1),
                    None => (self.live.len() as u32, 0),
                };
                assert_eq!((id.slot(), id.generation()), expected);
                self.live.push((id, row));
            }
            1 | 2 if !self.live.is_empty() => {
                let index = if command == 1 { 0 } else { self.live.len() - 1 };
                let (id, row) = self.live.swap_remove(index);
                assert_eq!(table.despawn(id), Some(row));
                self.vacant.push(id);
                self.stale.push(id);
            }
            3 if !self.live.is_empty() => {
                let (id, row) = &mut self.live[0];
                row.1 = serial;
                *table.get_mut(*id).unwrap().1 = serial;
            }
            4 => {
                for (_, (x, y)) in &mut self.live {
                    *x += *y;
                }
                let (_, (xs, ys)) = table.view_mut();
                for (x, y) in xs.iter_mut().zip(ys) {
                    *x += *y;
                }
            }
            _ => {}
        }
    }

    fn check(&self, table: &mut Table<Row>) {
        for &old in &self.stale {
            support::assert_rejected(table, old);
        }
        let (ids, (xs, ys)) = table.view();
        let n = self.live.len();
        assert_eq!([table.len(), ids.len(), xs.len(), ys.len()], [n; 4]);
        assert!(table.capacity() >= n);
        for (i, &(id, (x, y))) in self.live.iter().enumerate() {
            assert_eq!((ids[i], xs[i], ys[i]), (id, x, y));
            assert_eq!(table.get(id), Some((&x, &y)));
        }
    }
}

#[test]
fn all_seven_step_traces_over_five_commands_match_the_model() {
    for mut trace in 0..5u32.pow(7) {
        let mut table = Table::new();
        let mut model = Model::default();
        for serial in 1..=7 {
            model.step(&mut table, trace % 5, serial);
            model.check(&mut table);
            trace /= 5;
        }
    }
}
