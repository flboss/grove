#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntArithmetic {
    #[default]
    Checked,
    Saturating,
    Wrapping,
}

impl TryFrom<&str> for IntArithmetic {
    type Error = ();

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "checked" => Ok(Self::Checked),
            "saturating" => Ok(Self::Saturating),
            "wrapping" => Ok(Self::Wrapping),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DecArithmetic {
    #[default]
    Checked,
    Saturating,
}

impl TryFrom<&str> for DecArithmetic {
    type Error = ();

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "checked" => Ok(Self::Checked),
            "saturating" => Ok(Self::Saturating),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TableId(u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StructId(u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EnumId(u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RelationId(u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColumnId(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldId(u32);

impl TableId {
    pub fn new(index: usize) -> Self {
        TableId(index as u16)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl StructId {
    pub fn new(index: usize) -> Self {
        StructId(index as u16)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl EnumId {
    pub fn new(index: usize) -> Self {
        EnumId(index as u16)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl RelationId {
    pub fn new(index: usize) -> Self {
        RelationId(index as u16)
    }

    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl ColumnId {
    pub fn new(table: TableId, local: usize) -> Self {
        ColumnId(((table.0 as u32) << 16) | ((local as u32) & 0xFFFF))
    }

    pub fn table_id(self) -> TableId {
        TableId((self.0 >> 16) as u16)
    }

    pub fn local(self) -> usize {
        (self.0 & 0xFFFF) as usize
    }
}

impl FieldId {
    pub fn new(struct_id: StructId, local: usize) -> Self {
        FieldId(((struct_id.0 as u32) << 16) | ((local as u32) & 0xFFFF))
    }

    pub fn struct_id(self) -> StructId {
        StructId((self.0 >> 16) as u16)
    }

    pub fn local(self) -> usize {
        (self.0 & 0xFFFF) as usize
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ValidatedSchema {
    pub config: Config,
    pub roots: Vec<Root>,
    pub tables: Vec<Table>,
    pub structs: Vec<Struct>,
    pub enums: Vec<Enum>,
    pub relations: Vec<Relation>,
}

impl ValidatedSchema {
    pub fn relation_of_field(&self, field: FieldId) -> Option<RelationId> {
        self.relations
            .iter()
            .position(|r| {
                let (left, right) = r.endpoints();
                left == field || right == field
            })
            .map(RelationId::new)
    }

    pub fn enum_by_name(&self, name: &str) -> Option<(EnumId, &Enum)> {
        self.enums
            .iter()
            .position(|e| e.name == name)
            .map(|index| (EnumId::new(index), &self.enums[index]))
    }

    pub fn struct_by_name(&self, name: &str) -> Option<(StructId, &Struct)> {
        self.structs
            .iter()
            .position(|e| e.name == name)
            .map(|index| (StructId::new(index), &self.structs[index]))
    }

    pub fn struct_field(&self, struct_id: StructId, name: &str) -> Option<(FieldId, &Field)> {
        let struct_ = &self.structs[struct_id.index()];
        let local = struct_.fields.iter().position(|f| match f {
            Field::Value { name: n, .. }
            | Field::Array { name: n, .. }
            | Field::Ref { name: n, .. } => n == name,
        });
        local.map(|local| (FieldId::new(struct_id, local), &struct_.fields[local]))
    }

    pub fn column_name(&self, column_id: ColumnId) -> &str {
        &self.tables[column_id.table_id().index()].columns[column_id.local()].name
    }

    pub fn field(&self, field: FieldId) -> Option<&Field> {
        self.structs
            .get(field.struct_id().index())?
            .fields
            .get(field.local())
    }

    pub fn field_is_ref_owning(&self, field: FieldId) -> Option<bool> {
        let Some(Field::Ref { owning, .. }) = self.field(field) else {
            return None;
        };
        Some(*owning)
    }

    pub fn relation_has_owning_endpoint(&self, relation: &Relation) -> bool {
        let (left, right) = relation.endpoints();
        [left, right]
            .iter()
            .any(|endpoint| matches!(self.field(*endpoint), Some(Field::Ref { owning: true, .. })))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub int_arithmetic: IntArithmetic,
    pub float_checks: bool,
    pub dec_arithmetic: DecArithmetic,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            int_arithmetic: IntArithmetic::default(),
            float_checks: true,
            dec_arithmetic: DecArithmetic::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Root {
    pub name: String,
    pub struct_id: StructId,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: Option<ScalarType>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Struct {
    pub name: String,
    pub table: TableId,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EnumUnderlying {
    Int,
    String,
}

impl EnumUnderlying {
    pub fn scalar_type(self) -> ScalarType {
        match self {
            EnumUnderlying::Int => ScalarType::Int,
            EnumUnderlying::String => ScalarType::String,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Enum {
    pub name: String,
    pub underlying: EnumUnderlying,
    pub variants: Vec<EnumVariant>,
}

impl Enum {
    pub fn variant_index(&self, name: &str) -> Option<usize> {
        self.variants.iter().position(|v| v.name == name)
    }

    pub fn variant_index_by_value(&self, value: &EnumValue) -> Option<usize> {
        self.variants.iter().position(|v| &v.value == value)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariant {
    pub name: String,
    pub value: EnumValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EnumValue {
    Int(i64),
    String(String),
}

impl EnumValue {
    pub fn enum_underlying(&self) -> EnumUnderlying {
        match self {
            EnumValue::Int(_) => EnumUnderlying::Int,
            EnumValue::String(_) => EnumUnderlying::String,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Value {
        name: String,
        ty: ValueType,
        columns: Vec<ColumnId>,
    },
    Array {
        name: String,
        element: ValueType,
        link: ColumnId,
        storage: StorageTable,
    },
    Ref {
        name: String,
        target: StructId,
        optional: bool,
        is_list: bool,
        owning: bool,
    },
}

impl Field {
    pub fn name(&self) -> &str {
        match self {
            Field::Value { name, .. } | Field::Array { name, .. } | Field::Ref { name, .. } => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ValueType {
    Scalar(ScalarType),
    Enum(EnumId),
    Tuple(Vec<ValueType>),
    Optional(Box<ValueType>),
    Array {
        element: Box<ValueType>,
        storage: StorageTable,
    },
}

impl ValueType {
    pub fn has_array(&self) -> bool {
        match self {
            ValueType::Scalar(_) | ValueType::Enum(_) => false,
            ValueType::Tuple(elements) => elements.iter().any(Self::has_array),
            ValueType::Optional(inner) => inner.has_array(),
            ValueType::Array { .. } => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScalarType {
    Int,
    Float,
    Dec,
    String,
    Bytes,
    Bool,
    Instant,
    Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StorageTable {
    pub table: TableId,
    pub key: ColumnId,
    pub value: Vec<ColumnId>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Relation {
    OneToOne {
        owning: bool,
        left_ref: FieldId,
        right_ref: FieldId,
        fk: ColumnId,
        pk: ColumnId,
    },
    ManyToOne {
        owning: bool,
        left_ref: FieldId,
        right_ref: FieldId,
        fk: ColumnId,
        pk: ColumnId,
    },
    ManyToMany {
        left_ref: FieldId,
        right_ref: FieldId,
        join_table: TableId,
        left_col: ColumnId,
        left_pk: ColumnId,
        right_col: ColumnId,
        right_pk: ColumnId,
    },
}

impl Relation {
    pub fn endpoints(&self) -> (FieldId, FieldId) {
        match self {
            Relation::OneToOne {
                left_ref,
                right_ref,
                ..
            }
            | Relation::ManyToOne {
                left_ref,
                right_ref,
                ..
            }
            | Relation::ManyToMany {
                left_ref,
                right_ref,
                ..
            } => (*left_ref, *right_ref),
        }
    }
}
