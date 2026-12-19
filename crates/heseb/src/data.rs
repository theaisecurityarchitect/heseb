//! Reads data for tables row by row as the JSON comes in, without a tree of
//! all its values beside it.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;

use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{Deserialize, DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

use crate::decode::{Cx, suggest};
use crate::model::DataSet;

/// The most gaps in rows that are objects with different keys, in all data
/// together.
const MAX_GAPS: u64 = 4_000_000;

/// All the data of a workbook, by name.
pub(crate) type Sets = BTreeMap<String, DataSet>;

/// What the data may still hold.
pub(crate) struct Room {
    /// The values, and how many there were at first.
    values: Cell<u64>,
    most: u64,
    gaps: Cell<u64>,
    /// Whether reading stopped because there was no more room. The problem
    /// is recorded then.
    full: Cell<bool>,
}

impl Room {
    /// Room for so many values.
    pub(crate) const fn new(values: u64) -> Self {
        Self {
            values: Cell::new(values),
            most: values,
            gaps: Cell::new(MAX_GAPS),
            full: Cell::new(false),
        }
    }

    pub(crate) const fn full(&self) -> bool {
        self.full.get()
    }

    /// Takes a value. An error ends the reading.
    fn value<E: Error>(&self, cx: &mut Cx) -> Result<(), E> {
        match self.values.get().checked_sub(1) {
            Some(n) => {
                self.values.set(n);
                Ok(())
            }
            None => {
                cx.error(
                    format!("the data has more than {} values", self.most),
                    Some("leave out rows and columns that no table shows".into()),
                );
                self.full.set(true);
                Err(E::custom("too many values"))
            }
        }
    }

    fn gaps<E: Error>(&self, n: usize, cx: &mut Cx) -> Result<(), E> {
        match self.gaps.get().checked_sub(n as u64) {
            Some(n) => {
                self.gaps.set(n);
                Ok(())
            }
            None => {
                cx.error(
                    format!("the rows of the data leave out too many columns: up to {MAX_GAPS} values may be missing before the last one of their row"),
                    Some("the columns are in the order in which their names first appear; give those first that every row has, or hand the data over as { columns, rows }".into()),
                );
                self.full.set(true);
                Err(E::custom("too many gaps"))
            }
        }
    }
}

/// What is read depending on the kind of the JSON value that comes.
trait Shape<'de>: Sized {
    type Out;

    /// A value of a kind that is not read piece by piece.
    fn other(self, v: Value) -> Self::Out;

    fn map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Out, A::Error> {
        let v = Value::deserialize(MapAccessDeserializer::new(map))?;
        Ok(self.other(v))
    }

    fn seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Out, A::Error> {
        let v = Value::deserialize(SeqAccessDeserializer::new(seq))?;
        Ok(self.other(v))
    }
}

struct Any<S>(S);

impl<'de, S: Shape<'de>> DeserializeSeed<'de> for Any<S> {
    type Value = S::Out;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<S::Out, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de, S: Shape<'de>> Visitor<'de> for Any<S> {
    type Value = S::Out;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E: Error>(self) -> Result<S::Out, E> {
        Ok(self.0.other(Value::Null))
    }

    fn visit_bool<E: Error>(self, v: bool) -> Result<S::Out, E> {
        Ok(self.0.other(v.into()))
    }

    fn visit_i64<E: Error>(self, v: i64) -> Result<S::Out, E> {
        Ok(self.0.other(v.into()))
    }

    fn visit_u64<E: Error>(self, v: u64) -> Result<S::Out, E> {
        Ok(self.0.other(v.into()))
    }

    fn visit_f64<E: Error>(self, v: f64) -> Result<S::Out, E> {
        Ok(self.0.other(v.into()))
    }

    fn visit_str<E: Error>(self, v: &str) -> Result<S::Out, E> {
        Ok(self.0.other(v.into()))
    }

    fn visit_string<E: Error>(self, v: String) -> Result<S::Out, E> {
        Ok(self.0.other(v.into()))
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<S::Out, A::Error> {
        self.0.map(map)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<S::Out, A::Error> {
        self.0.seq(seq)
    }
}

/// A description whose data is read on its own. Anything in the place of the
/// data that is not an object stays in the description.
pub(crate) struct Description<'a> {
    pub cx: &'a mut Cx,
    pub room: &'a Room,
}

impl<'de> Shape<'de> for Description<'_> {
    type Out = (Value, Sets);

    fn other(self, v: Value) -> Self::Out {
        (v, Sets::new())
    }

    fn map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Out, A::Error> {
        let mut out = Map::new();
        let mut sets = Sets::new();
        while let Some(key) = map.next_key::<String>()? {
            if key != "data" {
                let v = map.next_value()?;
                out.insert(key, v);
                continue;
            }
            let room = self.room;
            let data = self
                .cx
                .key("data", |cx| map.next_value_seed(Any(Data { cx, room })))?;
            // The last one counts, as for every key.
            out.remove("data");
            sets.clear();
            match data {
                Ok(new) => sets = new,
                Err(v) => {
                    out.insert(key, v);
                }
            }
        }
        Ok((Value::Object(out), sets))
    }
}

/// The data by name, or what stands there instead.
struct Data<'a> {
    cx: &'a mut Cx,
    room: &'a Room,
}

impl<'de> Shape<'de> for Data<'_> {
    type Out = Result<Sets, Value>;

    fn other(self, v: Value) -> Self::Out {
        Err(v)
    }

    fn map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Out, A::Error> {
        let mut out = Sets::new();
        let room = self.room;
        while let Some(key) = map.next_key::<String>()? {
            let set = self
                .cx
                .key(&key, |cx| map.next_value_seed(Any(Set { cx, room })))?;
            match set {
                Some(set) => out.insert(key, set),
                None => out.remove(&key),
            };
        }
        Ok(Ok(out))
    }
}

/// Rows as objects, or columns and rows.
struct Set<'a> {
    cx: &'a mut Cx,
    room: &'a Room,
}

impl<'de> Shape<'de> for Set<'_> {
    type Out = Option<DataSet>;

    fn other(self, v: Value) -> Self::Out {
        self.cx
            .expected("data: an array of objects, or { columns, rows }", &v);
        None
    }

    /// Rows as objects: the columns are the keys in the order they first
    /// appear.
    fn seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Out, A::Error> {
        let mut columns = Columns::default();
        let mut rows = Vec::new();
        let room = self.room;
        let mut i = 0usize;
        loop {
            let row = self.cx.index(i, |cx| {
                seq.next_element_seed(Any(Record {
                    cx,
                    room,
                    columns: &mut columns,
                }))
            })?;
            let Some(row) = row else {
                break;
            };
            rows.extend(row);
            i += 1;
        }
        rows.shrink_to_fit();
        Ok(Some(DataSet {
            columns: columns.names,
            rows,
        }))
    }

    fn map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Out, A::Error> {
        let mut out = DataSet::default();
        let room = self.room;
        while let Some(key) = map.next_key::<String>()? {
            self.cx.key(&key, |cx| {
                match key.as_str() {
                    "columns" => {
                        let v: Value = map.next_value()?;
                        out.columns = <Vec<String> as crate::decode::Decode>::decode(&v, cx)
                            .unwrap_or_default();
                    }
                    "rows" => out.rows = map.next_value_seed(Any(Rows { cx, room }))?,
                    _ => {
                        map.next_value::<serde::de::IgnoredAny>()?;
                        cx.error(
                            format!("unknown property \"{key}\" in data"),
                            suggest(&key, &["columns", "rows"]),
                        );
                    }
                }
                Ok(())
            })?;
        }
        Ok(Some(out))
    }
}

/// The names of the columns of rows that are objects.
#[derive(Default)]
struct Columns {
    names: Vec<String>,
    places: HashMap<String, usize>,
}

/// The place of a column by its name. `guess` is where it is in a row with
/// the same keys as the first.
struct Place<'a> {
    columns: &'a mut Columns,
    guess: usize,
}

impl<'de> DeserializeSeed<'de> for Place<'_> {
    type Value = usize;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<usize, D::Error> {
        d.deserialize_str(self)
    }
}

impl Visitor<'_> for Place<'_> {
    type Value = usize;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a key")
    }

    fn visit_str<E: Error>(self, key: &str) -> Result<usize, E> {
        let Columns { names, places } = self.columns;
        if names.get(self.guess).is_some_and(|n| n == key) {
            return Ok(self.guess);
        }
        if let Some(&at) = places.get(key) {
            return Ok(at);
        }
        names.push(key.to_owned());
        places.insert(key.to_owned(), names.len() - 1);
        Ok(names.len() - 1)
    }
}

/// A row that is an object.
struct Record<'a> {
    cx: &'a mut Cx,
    room: &'a Room,
    columns: &'a mut Columns,
}

impl<'de> Shape<'de> for Record<'_> {
    type Out = Option<Vec<Value>>;

    fn other(self, v: Value) -> Self::Out {
        self.cx.expected("an object with a value per column", &v);
        None
    }

    fn map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Out, A::Error> {
        // A row ends with the last value it has.
        let mut row: Vec<Value> = Vec::new();
        let mut guess = 0;
        while let Some(at) = map.next_key_seed(Place {
            columns: self.columns,
            guess,
        })? {
            guess = at + 1;
            self.room.value(self.cx)?;
            if at >= row.len() {
                self.room.gaps(at - row.len(), self.cx)?;
                if row.is_empty() {
                    row.reserve_exact(self.columns.names.len().min(64).max(at + 1));
                }
                row.resize(at + 1, Value::Null);
            }
            let v: Value = map.next_value()?;
            row[at] = match plain(v) {
                Some(v) => v,
                None => {
                    let name = &self.columns.names[at];
                    self.cx.key(name, not_plain);
                    Value::Null
                }
            };
        }
        row.shrink_to_fit();
        Ok(Some(row))
    }
}

/// Rows that are arrays.
struct Rows<'a> {
    cx: &'a mut Cx,
    room: &'a Room,
}

impl<'de> Shape<'de> for Rows<'_> {
    type Out = Vec<Vec<Value>>;

    fn other(self, v: Value) -> Self::Out {
        self.cx.expected("an array of rows", &v);
        Vec::new()
    }

    fn seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Out, A::Error> {
        let mut rows: Vec<Vec<Value>> = Vec::new();
        let room = self.room;
        let mut i = 0usize;
        loop {
            let size = rows.last().map_or(0, Vec::len);
            let row = self
                .cx
                .index(i, |cx| seq.next_element_seed(Any(List { cx, room, size })))?;
            let Some(row) = row else {
                break;
            };
            rows.extend(row);
            i += 1;
        }
        rows.shrink_to_fit();
        Ok(rows)
    }
}

/// A row that is an array. `size` is how many values the one before had.
struct List<'a> {
    cx: &'a mut Cx,
    room: &'a Room,
    size: usize,
}

impl<'de> Shape<'de> for List<'_> {
    type Out = Option<Vec<Value>>;

    fn other(self, v: Value) -> Self::Out {
        self.cx.expected("an array of values", &v);
        None
    }

    fn seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Out, A::Error> {
        let mut row: Vec<Value> = Vec::new();
        while let Some(v) = seq.next_element::<Value>()? {
            self.room.value(self.cx)?;
            if row.is_empty() {
                row.reserve_exact(self.size.clamp(1, 64));
            }
            let at = row.len();
            row.push(match plain(v) {
                Some(v) => v,
                None => {
                    self.cx.index(at, not_plain);
                    Value::Null
                }
            });
        }
        row.shrink_to_fit();
        Ok(Some(row))
    }
}

/// A value a cell can take. `None` for an array or an object.
fn plain(v: Value) -> Option<Value> {
    match v {
        Value::Array(_) | Value::Object(_) => None,
        Value::String(mut s) => {
            s.shrink_to_fit();
            Some(Value::String(s))
        }
        other => Some(other),
    }
}

fn not_plain(cx: &mut Cx) {
    cx.error(
        "a value in data is a text, a number, true, false or null",
        None,
    );
}

/// Reads a description and the data in it.
pub(crate) fn description(
    json: &str,
    cx: &mut Cx,
    room: &Room,
) -> Result<(Value, Sets), serde_json::Error> {
    let mut de = serde_json::Deserializer::from_str(json);
    let out = Any(Description { cx, room }).deserialize(&mut de)?;
    de.end()?;
    Ok(out)
}

/// Why data handed over could not be read.
pub(crate) enum Bad {
    Json(serde_json::Error),
    /// It is not an object.
    Shape(Value),
}

/// Reads data handed over beside a description, of up to so many bytes.
pub(crate) fn handed_over(
    data: &mut dyn Read,
    most: u64,
    cx: &mut Cx,
    room: &Room,
) -> Result<Sets, Bad> {
    let data = std::io::BufReader::with_capacity(
        1 << 16,
        Bounded {
            data,
            left: most,
            most,
        },
    );
    let mut de = serde_json::Deserializer::from_reader(data);
    let out = cx
        .key("data", |cx| Any(Data { cx, room }).deserialize(&mut de))
        .map_err(Bad::Json)?;
    de.end().map_err(Bad::Json)?;
    out.map_err(Bad::Shape)
}

/// Gives an error, and not an end, after too many bytes.
struct Bounded<'a> {
    data: &'a mut dyn Read,
    left: u64,
    most: u64,
}

impl Read for Bounded<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.data.read(buf)?;
        match self.left.checked_sub(n as u64) {
            Some(left) => self.left = left,
            None => {
                return Err(std::io::Error::other(format!(
                    "it has more than {} bytes",
                    self.most
                )));
            }
        }
        Ok(n)
    }
}

/// Reads a set of data from a value that is there already.
pub(crate) fn set(v: &Value, cx: &mut Cx) -> Option<DataSet> {
    let room = Room::new(u64::MAX);
    let set = Any(Set { cx, room: &room }).deserialize(v);
    set.ok().flatten()
}
