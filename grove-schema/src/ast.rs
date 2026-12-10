use std::fmt;

use grove_types::{Span, Spanned};

pub use crate::validated::{DecArithmetic, IntArithmetic};

#[derive(Debug, Clone, PartialEq)]
pub struct Schema {
    pub roots: Vec<RootCollection>,
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
    pub config: Option<Spanned<ConfigBlock>>,
    pub relations: Vec<Relation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigBlock {
    pub int_arithmetic: Option<Spanned<IntArithmetic>>,
    pub float_checks: Option<Spanned<bool>>,
    pub dec_arithmetic: Option<Spanned<DecArithmetic>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RootCollection {
    pub name: Spanned<String>,
    pub table: Option<Spanned<String>>,
    pub struct_name: Spanned<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructDef {
    pub name: Spanned<String>,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: Spanned<String>,
    pub exposed_type: TypeExpr,
    pub column: Option<ColumnMapping>,
    pub non_owning: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumDef {
    pub name: Spanned<String>,
    pub variants: Vec<EnumVariantDef>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariantDef {
    pub name: Spanned<String>,
    pub value: Spanned<EnumValue>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EnumValue {
    Int(i64),
    String(String),
}

impl fmt::Display for EnumValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EnumValue::Int(n) => write!(f, "{n}"),
            EnumValue::String(s) => write!(f, "{s:?}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeExpr {
    Primitive(Spanned<BuiltinType>),
    Named(Spanned<String>),
    Optional {
        inner: Box<TypeExpr>,
        span: Span,
    },
    List {
        element: Box<TypeExpr>,
        via: Option<ListStorage>,
        span: Span,
    },
    Tuple {
        elements: Vec<TypeExpr>,
        span: Span,
    },
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Primitive(spanned) => spanned.span,
            TypeExpr::Named(spanned) => spanned.span,
            TypeExpr::Optional { span, .. } => *span,
            TypeExpr::List { span, .. } => *span,
            TypeExpr::Tuple { span, .. } => *span,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinType {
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
pub enum ColumnMapping {
    Single(Spanned<String>),
    Multi(Vec<Spanned<String>>),
}

impl ColumnMapping {
    pub fn span(&self) -> Span {
        match self {
            ColumnMapping::Single(col) => col.span,
            ColumnMapping::Multi(cols) => cols
                .iter()
                .map(|col| col.span)
                .reduce(|mut acc, span| {
                    acc.end = span.end;
                    acc
                })
                .unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListStorage {
    pub table: Spanned<String>,
    pub key_col: Spanned<String>,
    pub value: ColumnMapping,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Relation {
    pub child: RelationEndpoint,
    pub kind: Spanned<RelationKind>,
    pub parent: RelationEndpoint,
    pub fk: FkMapping,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RelationEndpoint {
    pub struct_name: Spanned<String>,
    pub field_name: Spanned<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationKind {
    OneToOne { owning: bool },
    ManyToOne { owning: bool },
    ManyToMany,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnRef {
    pub table: Spanned<String>,
    pub col: Spanned<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JoinColumn {
    pub join_col: Spanned<String>,
    pub target: ColumnRef,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FkMapping {
    Direct {
        child: ColumnRef,
        parent: ColumnRef,
    },
    Indirect {
        join_table: Spanned<String>,
        a: JoinColumn,
        b: JoinColumn,
    },
}
