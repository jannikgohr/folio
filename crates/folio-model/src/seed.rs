//! A document written the same way on every machine, down to the byte.

use std::sync::Arc;

use yrs::encoding::write::Write;
use yrs::updates::encoder::{Encoder, EncoderV1};
use yrs::{Any, ClientID, ID, ReadTxn, StateVector, Transact};

use crate::block::Block;
use crate::doc::{Doc, Origin, Parent, Result};
use crate::schema::Schema;
use crate::tree::BlockId;

impl Doc {
    /// The whole of a new doc that holds `blocks`, as a v1 update. The same
    /// arguments give the same bytes on every machine, so two replicas that
    /// seed the same content apart end up with one copy of it.
    ///
    /// New blocks take their ids from `ids`, called in pre-order. Seeds of
    /// different content need different client ids: seeds that share one
    /// share its clocks, and a replica keeps only the first it gets.
    pub fn seed(
        schema: Arc<Schema>,
        client_id: u64,
        blocks: &[Block],
        ids: impl FnMut() -> BlockId + 'static,
    ) -> Result<Vec<u8>> {
        let mut doc = Doc::with_client_id(schema, client_id);
        doc.edit(Origin::System, |edit| {
            edit.seed_ids = Some(Box::new(ids));
            edit.insert_trees(Parent::Root, 0, blocks)
        })?;
        let mut encoder = Canonical(EncoderV1::new());
        doc.ydoc.transact().encode_state_as_update(&StateVector::default(), &mut encoder);
        Ok(encoder.to_vec())
    }
}

/// The v1 encoding, with the keys of maps in order. Yrs writes them in
/// the random order of its hash maps.
struct Canonical(EncoderV1);

impl Canonical {
    fn any(&mut self, any: &Any) {
        match any {
            Any::Map(map) => {
                self.0.write_u8(118);
                self.0.write_var(map.len() as u64);
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                for (key, value) in entries {
                    self.0.write_string(key);
                    self.any(value);
                }
            }
            Any::Array(values) => {
                self.0.write_u8(117);
                self.0.write_var(values.len() as u64);
                for value in values.iter() {
                    self.any(value);
                }
            }
            _ => self.0.write_any(any),
        }
    }
}

fn json(any: &Any, buf: &mut String) {
    match any {
        Any::Map(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            buf.push('{');
            for (i, (key, value)) in entries.into_iter().enumerate() {
                if i > 0 {
                    buf.push(',');
                }
                json(&Any::from(key.as_str()), buf);
                buf.push(':');
                json(value, buf);
            }
            buf.push('}');
        }
        Any::Array(values) => {
            buf.push('[');
            for (i, value) in values.iter().enumerate() {
                if i > 0 {
                    buf.push(',');
                }
                json(value, buf);
            }
            buf.push(']');
        }
        // `to_json` writes over the start of the buffer it is given.
        _ => {
            let mut leaf = String::new();
            any.to_json(&mut leaf);
            buf.push_str(&leaf);
        }
    }
}

impl Write for Canonical {
    fn write_all(&mut self, buf: &[u8]) {
        self.0.write_all(buf);
    }
}

impl Encoder for Canonical {
    fn to_vec(self) -> Vec<u8> {
        self.0.to_vec()
    }

    fn reset_ds_cur_val(&mut self) {
        self.0.reset_ds_cur_val();
    }

    fn write_ds_clock(&mut self, clock: u32) {
        self.0.write_ds_clock(clock);
    }

    fn write_ds_len(&mut self, len: u32) {
        self.0.write_ds_len(len);
    }

    fn write_left_id(&mut self, id: &ID) {
        self.0.write_left_id(id);
    }

    fn write_right_id(&mut self, id: &ID) {
        self.0.write_right_id(id);
    }

    fn write_client(&mut self, client: ClientID) {
        self.0.write_client(client);
    }

    fn write_info(&mut self, info: u8) {
        self.0.write_info(info);
    }

    fn write_parent_info(&mut self, is_y_key: bool) {
        self.0.write_parent_info(is_y_key);
    }

    fn write_type_ref(&mut self, info: u8) {
        self.0.write_type_ref(info);
    }

    fn write_len(&mut self, len: u32) {
        self.0.write_len(len);
    }

    fn write_any(&mut self, any: &Any) {
        self.any(any);
    }

    fn write_json(&mut self, any: &Any) {
        let mut buf = String::new();
        json(any, &mut buf);
        self.0.write_string(&buf);
    }

    fn write_key(&mut self, string: &str) {
        self.0.write_key(string);
    }
}
