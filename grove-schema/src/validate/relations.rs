use super::error::SchemaValidationError;
use crate::ast::{FkMapping, RelationKind};
use crate::validated::{ColumnId, Field, FieldId, Relation, StructId, TableId};

use super::Builder;

impl<'s> Builder<'s> {
    pub(super) fn stage_relations(&mut self) {
        for rel in &self.schema.relations {
            let Some(&left) = self.struct_index.get(rel.left.struct_name.as_str()) else {
                continue;
            };
            let Some(&right) = self.struct_index.get(rel.right.struct_name.as_str()) else {
                continue;
            };
            let is_self = left == right;
            let kind = rel.kind.value;
            if is_self
                && matches!(
                    kind,
                    RelationKind::OneToOne { owning: true }
                        | RelationKind::ManyToOne { owning: true }
                )
            {
                self.emit_error(SchemaValidationError::SelfOwningRelation {
                    span: rel.kind.span,
                });
                continue;
            }

            let left_fid = self
                .field_index
                .get(&(rel.left.struct_name.as_str(), rel.left.field_name.as_str()))
                .copied();
            let right_fid = self
                .field_index
                .get(&(
                    rel.right.struct_name.as_str(),
                    rel.right.field_name.as_str(),
                ))
                .copied();

            let (Some(left_fid), Some(right_fid)) = (left_fid, right_fid) else {
                for (fid, endpoint) in [(left_fid, &rel.left), (right_fid, &rel.right)] {
                    if fid.is_none() {
                        self.emit_error(SchemaValidationError::RelationEndpointMissing {
                            span: endpoint.field_name.span,
                            struct_name: endpoint.struct_name.value.clone(),
                            field: endpoint.field_name.value.clone(),
                        });
                    }
                }
                continue;
            };

            if left_fid == right_fid {
                self.emit_error(SchemaValidationError::DuplicateEndpoint {
                    span: rel.left.field_name.span,
                    struct_name: rel.left.struct_name.value.clone(),
                    field: rel.left.field_name.value.clone(),
                });
                continue;
            }
            if self.field_is_relation_endpoint(left_fid) {
                self.emit_error(SchemaValidationError::DuplicateEndpoint {
                    span: rel.left.field_name.span,
                    struct_name: rel.left.struct_name.value.clone(),
                    field: rel.left.field_name.value.clone(),
                });
                continue;
            }
            if self.field_is_relation_endpoint(right_fid) {
                self.emit_error(SchemaValidationError::DuplicateEndpoint {
                    span: rel.right.field_name.span,
                    struct_name: rel.right.struct_name.value.clone(),
                    field: rel.right.field_name.value.clone(),
                });
                continue;
            }

            let left_field =
                self.structs[left_fid.struct_id().index()].fields[left_fid.local()].clone();
            let right_field =
                self.structs[right_fid.struct_id().index()].fields[right_fid.local()].clone();

            let left_shape = match &left_field {
                Field::Ref {
                    owning,
                    is_list,
                    optional,
                    ..
                } => Some(EndpointShape {
                    owning: *owning,
                    is_list: *is_list,
                    optional: Some(*optional),
                }),
                _ => {
                    self.emit_error(SchemaValidationError::EndpointShapeMismatch {
                        span: rel.left.field_name.span,
                        struct_name: rel.left.struct_name.value.clone(),
                        field: rel.left.field_name.value.clone(),
                    });
                    None
                }
            };
            let right_shape = match &right_field {
                Field::Ref {
                    owning,
                    is_list,
                    optional,
                    ..
                } => Some(EndpointShape {
                    owning: *owning,
                    is_list: *is_list,
                    optional: Some(*optional),
                }),
                _ => {
                    self.emit_error(SchemaValidationError::EndpointShapeMismatch {
                        span: rel.right.field_name.span,
                        struct_name: rel.right.struct_name.value.clone(),
                        field: rel.right.field_name.value.clone(),
                    });
                    None
                }
            };

            if let (Some(left_shape), Some(right_shape)) = (left_shape, right_shape) {
                let (expect_left, expect_right) = expected_endpoint_shapes(kind);
                if !expect_left.accepts(left_shape) {
                    self.emit_error(SchemaValidationError::EndpointShapeMismatch {
                        span: rel.left.field_name.span,
                        struct_name: rel.left.struct_name.value.clone(),
                        field: rel.left.field_name.value.clone(),
                    });
                }
                if !expect_right.accepts(right_shape) {
                    self.emit_error(SchemaValidationError::EndpointShapeMismatch {
                        span: rel.right.field_name.span,
                        struct_name: rel.right.struct_name.value.clone(),
                        field: rel.right.field_name.value.clone(),
                    });
                }
            }

            if let (
                Field::Ref {
                    target: left_target,
                    ..
                },
                Field::Ref {
                    target: right_target,
                    ..
                },
            ) = (&left_field, &right_field)
            {
                if *left_target != right {
                    self.emit_error(SchemaValidationError::EndpointTargetMismatch {
                        span: rel.left.field_name.span,
                        struct_name: rel.left.struct_name.value.clone(),
                        field: rel.left.field_name.value.clone(),
                        actual: self.structs[left_target.index()].name.clone(),
                        expected: self.structs[right.index()].name.clone(),
                    });
                }
                if *right_target != left {
                    self.emit_error(SchemaValidationError::EndpointTargetMismatch {
                        span: rel.right.field_name.span,
                        struct_name: rel.right.struct_name.value.clone(),
                        field: rel.right.field_name.value.clone(),
                        actual: self.structs[right_target.index()].name.clone(),
                        expected: self.structs[left.index()].name.clone(),
                    });
                }
            }

            let columns = match self.resolve_relation_columns(rel, left, right) {
                Ok(columns) => columns,
                Err(err) => {
                    self.emit_error(err);
                    continue;
                }
            };

            let relation = match kind {
                RelationKind::OneToOne { owning } => {
                    let RelationColumns::Direct { fk, pk } = columns else {
                        unreachable!("OneToOne uses a direct FK mapping")
                    };
                    Relation::OneToOne {
                        owning,
                        left_ref: left_fid,
                        right_ref: right_fid,
                        fk,
                        pk,
                    }
                }
                RelationKind::ManyToOne { owning } => {
                    let RelationColumns::Direct { fk, pk } = columns else {
                        unreachable!("ManyToOne uses a direct FK mapping")
                    };
                    Relation::ManyToOne {
                        owning,
                        left_ref: left_fid,
                        right_ref: right_fid,
                        fk,
                        pk,
                    }
                }
                RelationKind::ManyToMany => {
                    let RelationColumns::Indirect {
                        join_table,
                        left_col,
                        left_pk,
                        right_col,
                        right_pk,
                    } = columns
                    else {
                        unreachable!("ManyToMany uses a join-table mapping")
                    };
                    Relation::ManyToMany {
                        left_ref: left_fid,
                        right_ref: right_fid,
                        join_table,
                        left_col,
                        left_pk,
                        right_col,
                        right_pk,
                    }
                }
            };
            self.relations.push(relation);
        }
    }

    fn field_is_relation_endpoint(&self, fid: FieldId) -> bool {
        self.relations.iter().any(|r| {
            let (left, right) = r.endpoints();
            left == fid || right == fid
        })
    }

    fn resolve_relation_columns(
        &self,
        rel: &'s crate::ast::Relation,
        left: StructId,
        right: StructId,
    ) -> Result<RelationColumns, SchemaValidationError> {
        let left_tid = self.struct_table[left.index()];
        let right_tid = self.struct_table[right.index()];
        let is_many_to_many = matches!(rel.kind.value, RelationKind::ManyToMany);
        match &rel.fk {
            FkMapping::Direct { fk, pk } => {
                if is_many_to_many {
                    return Err(SchemaValidationError::DirectOnManyToMany {
                        span: rel.kind.span,
                    });
                }
                let fk = self
                    .column_index
                    .get(&(left_tid, fk.col.as_str()))
                    .copied()
                    .expect("relation FK column claimed in physical stage");
                let pk = self
                    .column_index
                    .get(&(right_tid, pk.col.as_str()))
                    .copied()
                    .expect("relation PK column claimed in physical stage");
                Ok(RelationColumns::Direct { fk, pk })
            }
            FkMapping::Indirect {
                join_table,
                left,
                right,
            } => {
                if !is_many_to_many {
                    return Err(SchemaValidationError::ViaOnDirect {
                        span: rel.kind.span,
                    });
                }
                let j_tid = self.table_index[join_table.as_str()];
                let left_col = self
                    .column_index
                    .get(&(j_tid, left.join_col.as_str()))
                    .copied()
                    .expect("join column claimed in stage II");
                let left_pk = self
                    .column_index
                    .get(&(left_tid, left.target.col.as_str()))
                    .copied()
                    .expect("join target column claimed in stage II");
                let right_col = self
                    .column_index
                    .get(&(j_tid, right.join_col.as_str()))
                    .copied()
                    .expect("join column claimed in stage II");
                let right_pk = self
                    .column_index
                    .get(&(right_tid, right.target.col.as_str()))
                    .copied()
                    .expect("join target column claimed in stage II");
                Ok(RelationColumns::Indirect {
                    join_table: j_tid,
                    left_col,
                    left_pk,
                    right_col,
                    right_pk,
                })
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EndpointShape {
    owning: bool,
    is_list: bool,
    optional: Option<bool>,
}

impl EndpointShape {
    fn non_owning_single(optional: bool) -> Self {
        EndpointShape {
            owning: false,
            is_list: false,
            optional: Some(optional),
        }
    }

    fn non_owning_list() -> Self {
        EndpointShape {
            owning: false,
            is_list: true,
            optional: Some(false),
        }
    }

    fn owning_single() -> Self {
        EndpointShape {
            owning: true,
            is_list: false,
            optional: None,
        }
    }

    fn owning_list() -> Self {
        EndpointShape {
            owning: true,
            is_list: true,
            optional: Some(false),
        }
    }

    fn accepts(self, actual: EndpointShape) -> bool {
        self.owning == actual.owning
            && self.is_list == actual.is_list
            && self
                .optional
                .is_none_or(|optional| Some(optional) == actual.optional)
    }
}

fn expected_endpoint_shapes(kind: RelationKind) -> (EndpointShape, EndpointShape) {
    match kind {
        RelationKind::OneToOne { owning: true } => (
            EndpointShape::non_owning_single(false),
            EndpointShape::owning_single(),
        ),
        RelationKind::OneToOne { owning: false } => (
            EndpointShape::non_owning_single(true),
            EndpointShape::non_owning_single(true),
        ),
        RelationKind::ManyToOne { owning: true } => (
            EndpointShape::non_owning_single(false),
            EndpointShape::owning_list(),
        ),
        RelationKind::ManyToOne { owning: false } => (
            EndpointShape::non_owning_single(true),
            EndpointShape::non_owning_list(),
        ),
        RelationKind::ManyToMany => (
            EndpointShape::non_owning_list(),
            EndpointShape::non_owning_list(),
        ),
    }
}

enum RelationColumns {
    Direct {
        fk: ColumnId,
        pk: ColumnId,
    },
    Indirect {
        join_table: TableId,
        left_col: ColumnId,
        left_pk: ColumnId,
        right_col: ColumnId,
        right_pk: ColumnId,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_schema;
    use crate::validate::tests::codes;

    fn stage_relations(source: &str, f: impl FnOnce(&Builder<'_>)) {
        let (schema, parse_diags) = parse_schema(source);
        assert!(
            parse_diags.is_empty(),
            "expected no parse errors: {parse_diags:?}"
        );
        let schema = schema.expect("source should parse");
        let mut builder = Builder::new(&schema);
        builder.stage_enums();
        builder.stage_identity();
        builder.stage_physical();
        builder.stage_structs();
        builder.stage_relations();
        f(&builder);
    }

    #[test]
    fn relations_one_to_one() {
        stage_relations(
            "root profiles: Profile; root users: User; \
             struct Profile { bio: String, user: &User } struct User { profile: Profile } \
             rel Profile.user <=> User.profile (profiles.user_id -> users.id);",
            |b| {
                assert!(b.diags.is_empty());
                assert_eq!(b.relations.len(), 1);
                let profile = *b.struct_index.get("Profile").unwrap();
                let user = *b.struct_index.get("User").unwrap();
                let Relation::OneToOne {
                    owning,
                    left_ref,
                    right_ref,
                    fk,
                    pk,
                } = &b.relations[0]
                else {
                    panic!("expected OneToOne");
                };
                assert!(*owning);
                assert_eq!(*left_ref, FieldId::new(profile, 1));
                assert_eq!(*right_ref, FieldId::new(user, 0));
                assert_eq!(
                    *fk,
                    b.column_index[&(b.struct_table[profile.index()], "user_id")]
                );
                assert_eq!(*pk, b.column_index[&(b.struct_table[user.index()], "id")]);
                assert!(matches!(
                    b.structs[profile.index()].fields[1],
                    Field::Ref {
                        name: ref n,
                        target,
                        is_list: false,
                        optional: false,
                        owning: false,
                    } if n == "user" && target == user
                ));
            },
        );
    }

    #[test]
    fn relations_many_to_one() {
        stage_relations(
            "root users: User; struct User { orders: List<Order> } \
             struct Order { total: Dec, user: &User } \
             rel Order.user <<=> User.orders (orders.user_id -> users.id);",
            |b| {
                assert!(b.diags.is_empty());
                let user = *b.struct_index.get("User").unwrap();
                let order = *b.struct_index.get("Order").unwrap();
                let Relation::ManyToOne {
                    owning,
                    left_ref,
                    right_ref,
                    fk,
                    pk,
                } = &b.relations[0]
                else {
                    panic!("expected ManyToOne");
                };
                assert!(*owning);
                assert_eq!(*left_ref, FieldId::new(order, 1));
                assert_eq!(*right_ref, FieldId::new(user, 0));
                assert_eq!(
                    *fk,
                    b.column_index[&(b.struct_table[order.index()], "user_id")]
                );
                assert_eq!(*pk, b.column_index[&(b.struct_table[user.index()], "id")]);
            },
        );
    }

    #[test]
    fn relations_self_reference() {
        stage_relations(
            "root users: User; struct User { manager: &?User, subordinates: &List<User> } \
             rel User.manager <<-> User.subordinates (users.manager_id -> users.id);",
            |b| {
                assert!(b.diags.is_empty());
                let user = *b.struct_index.get("User").unwrap();
                let Relation::ManyToOne {
                    owning,
                    left_ref,
                    right_ref,
                    fk,
                    pk,
                } = &b.relations[0]
                else {
                    panic!("expected ManyToOne");
                };
                assert!(!*owning);
                assert_eq!(*left_ref, FieldId::new(user, 0));
                assert_eq!(*right_ref, FieldId::new(user, 1));
                assert_eq!(
                    *fk,
                    b.column_index[&(b.struct_table[user.index()], "manager_id")]
                );
                assert_eq!(*pk, b.column_index[&(b.struct_table[user.index()], "id")]);
                assert!(matches!(
                    b.structs[user.index()].fields[1],
                    Field::Ref {
                        name: ref n,
                        target,
                        is_list: true,
                        optional: false,
                        owning: false,
                    } if n == "subordinates" && target == user
                ));
            },
        );
    }

    #[test]
    fn relations_non_owning_many_to_one() {
        stage_relations(
            "root images: Image; root messages: Message; \
             struct Image { uploaded: Instant, messages: &List<Message> } \
             struct Message { text: String, image: &?Image } \
             rel Message.image <<-> Image.messages (messages.image_id -> images.id);",
            |b| {
                assert!(b.diags.is_empty());
                let image = *b.struct_index.get("Image").unwrap();
                let message = *b.struct_index.get("Message").unwrap();
                let Relation::ManyToOne {
                    owning,
                    left_ref,
                    right_ref,
                    fk,
                    pk,
                } = &b.relations[0]
                else {
                    panic!("expected ManyToOne");
                };
                assert!(!*owning);
                assert_eq!(*left_ref, FieldId::new(message, 1));
                assert_eq!(*right_ref, FieldId::new(image, 1));
                assert_eq!(
                    *fk,
                    b.column_index[&(b.struct_table[message.index()], "image_id")]
                );
                assert_eq!(*pk, b.column_index[&(b.struct_table[image.index()], "id")]);
                assert!(matches!(
                    b.structs[image.index()].fields[1],
                    Field::Ref {
                        name: ref n,
                        target,
                        is_list: true,
                        owning: false,
                        ..
                    } if n == "messages" && target == message
                ));
                assert!(matches!(
                    b.structs[message.index()].fields[1],
                    Field::Ref {
                        name: ref n,
                        target,
                        is_list: false,
                        optional: true,
                        owning: false,
                    } if n == "image" && target == image
                ));
            },
        );
    }

    #[test]
    fn relations_many_to_many() {
        stage_relations(
            "root roles: Role; root users: User; struct Role { name: String, users: &List<User> } \
             struct User { name: String, roles: &List<Role> } \
             rel Role.users <<->> User.roles via user_roles[role_id -> roles.id, user_id -> users.id];",
            |b| {
                assert!(b.diags.is_empty());
                let role = *b.struct_index.get("Role").unwrap();
                let user = *b.struct_index.get("User").unwrap();
                let Relation::ManyToMany {
                    left_ref,
                    right_ref,
                    join_table,
                    left_col,
                    left_pk,
                    right_col,
                    right_pk,
                } = &b.relations[0]
                else {
                    panic!("expected ManyToMany");
                };
                assert_eq!(*left_ref, FieldId::new(role, 1));
                assert_eq!(*right_ref, FieldId::new(user, 1));
                assert_eq!(b.tables[join_table.index()].name, "user_roles");
                assert_eq!(*left_col, b.column_index[&(*join_table, "role_id")]);
                assert_eq!(
                    *left_pk,
                    b.column_index[&(b.struct_table[role.index()], "id")]
                );
                assert_eq!(*right_col, b.column_index[&(*join_table, "user_id")]);
                assert_eq!(
                    *right_pk,
                    b.column_index[&(b.struct_table[user.index()], "id")]
                );
                assert!(matches!(
                    b.structs[role.index()].fields[1],
                    Field::Ref {
                        name: ref n,
                        is_list: true,
                        owning: false,
                        ..
                    } if n == "users"
                ));
                assert!(matches!(
                    b.structs[user.index()].fields[1],
                    Field::Ref {
                        name: ref n,
                        is_list: true,
                        owning: false,
                        ..
                    } if n == "roles"
                ));
            },
        );
    }

    #[test]
    fn relation_endpoint_undeclared() {
        stage_relations(
            "root users: User; struct User {} struct Order {} \
             rel Order.user <<=> User.orders (orders.user_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0013", "SV0013"]);
                assert!(b.relations.is_empty());
            },
        );
    }

    #[test]
    fn endpoint_shape_mismatch() {
        stage_relations(
            "root users: User; struct User { orders: Order } struct Order { user: &User } \
             rel Order.user <<=> User.orders (orders.user_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0014"]);
                assert_eq!(b.relations.len(), 1);
            },
        );
    }

    #[test]
    fn endpoint_target_mismatch() {
        stage_relations(
            "root users: User; root roles: Role; \
             struct User { orders: List<Role> } struct Order { user: &Role } struct Role {} \
             rel Order.user <<=> User.orders (orders.user_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0016", "SV0016"]);
                assert_eq!(b.relations.len(), 1);
            },
        );
    }

    #[test]
    fn value_endpoint_reported() {
        stage_relations(
            "root profiles: Profile; root users: User; \
             struct Profile { user: String, bio: String } struct User { profile: Profile } \
             rel Profile.user <=> User.profile (profiles.user_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0014"]);
                assert_eq!(b.relations.len(), 1);
            },
        );
    }

    #[test]
    fn duplicate_endpoint_excluded() {
        stage_relations(
            "root users: User; root orders: Order; \
             struct User { a: List<Order>, b: List<Order> } struct Order { user: &User } \
             rel Order.user <<=> User.a (orders.user_id -> users.id); \
             rel Order.user <<=> User.b (orders.user_id2 -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0019"]);
                assert_eq!(b.relations.len(), 1);
            },
        );
    }

    #[test]
    fn relation_self_endpoint_excluded() {
        stage_relations(
            "root users: User; struct User { profile: &?User } \
             rel User.profile <-> User.profile (users.a_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0019"]);
                assert!(b.relations.is_empty());
            },
        );
    }

    #[test]
    fn via_on_direct_rejected() {
        stage_relations(
            "root users: User; struct User { orders: List<Order> } struct Order { user: &User } \
             rel Order.user <<=> User.orders via user_roles[order_id -> orders.id, user_id -> users.id];",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0017"]);
                assert!(b.relations.is_empty());
            },
        );
    }

    #[test]
    fn column_mismatch_n_m_direct() {
        stage_relations(
            "root users: User; root roles: Role; \
             struct User { roles: &List<Role> } struct Role { users: &List<User> } \
             rel Role.users <<->> User.roles (roles.user_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0018"]);
                assert!(b.relations.is_empty());
            },
        );
    }

    #[test]
    fn relations_non_owning_one_to_one() {
        stage_relations(
            "root users: User; root profiles: Profile; \
             struct User { profile: &?Profile } struct Profile { user: &?User } \
             rel Profile.user <-> User.profile (profiles.user_id -> users.id);",
            |b| {
                assert!(b.diags.is_empty());
                let user = *b.struct_index.get("User").unwrap();
                let profile = *b.struct_index.get("Profile").unwrap();
                let Relation::OneToOne {
                    owning,
                    left_ref,
                    right_ref,
                    fk,
                    pk,
                } = &b.relations[0]
                else {
                    panic!("expected OneToOne");
                };
                assert!(!*owning);
                assert_eq!(*left_ref, FieldId::new(profile, 0));
                assert_eq!(*right_ref, FieldId::new(user, 0));
                assert_eq!(
                    *fk,
                    b.column_index[&(b.struct_table[profile.index()], "user_id")]
                );
                assert_eq!(*pk, b.column_index[&(b.struct_table[user.index()], "id")]);
            },
        );
    }

    #[test]
    fn relations_self_non_owning_one_to_one() {
        stage_relations(
            "root users: User; struct User { a: &?User, b: &?User } \
             rel User.a <-> User.b (users.a_id -> users.id);",
            |b| {
                assert!(b.diags.is_empty());
                let user = *b.struct_index.get("User").unwrap();
                let Relation::OneToOne {
                    owning,
                    left_ref,
                    right_ref,
                    fk,
                    pk,
                } = &b.relations[0]
                else {
                    panic!("expected OneToOne");
                };
                assert!(!*owning);
                assert_eq!(*left_ref, FieldId::new(user, 0));
                assert_eq!(*right_ref, FieldId::new(user, 1));
                assert_eq!(*fk, b.column_index[&(b.struct_table[user.index()], "a_id")]);
                assert_eq!(*pk, b.column_index[&(b.struct_table[user.index()], "id")]);
            },
        );
    }

    #[test]
    fn relations_self_many_to_many() {
        stage_relations(
            "root nodes: Node; struct Node { id: Int, links: &List<Node>, backlinks: &List<Node> } \
             rel Node.links <<->> Node.backlinks \
             via node_edges[from_id -> nodes.id, to_id -> nodes.id];",
            |b| {
                assert!(b.diags.is_empty());
                let node = *b.struct_index.get("Node").unwrap();
                let Relation::ManyToMany {
                    left_ref,
                    right_ref,
                    join_table,
                    left_col,
                    left_pk,
                    right_col,
                    right_pk,
                } = &b.relations[0]
                else {
                    panic!("expected ManyToMany");
                };
                assert_eq!(*left_ref, FieldId::new(node, 1));
                assert_eq!(*right_ref, FieldId::new(node, 2));
                assert_eq!(b.tables[join_table.index()].name, "node_edges");
                assert_eq!(*left_col, b.column_index[&(*join_table, "from_id")]);
                assert_eq!(
                    *left_pk,
                    b.column_index[&(b.struct_table[node.index()], "id")]
                );
                assert_eq!(*right_col, b.column_index[&(*join_table, "to_id")]);
                assert_eq!(
                    *right_pk,
                    b.column_index[&(b.struct_table[node.index()], "id")]
                );
            },
        );
    }

    #[test]
    fn owning_one_to_one_optional_parent() {
        stage_relations(
            "root users: User; struct User { profile: ?Profile } struct Profile { user: &User } \
             rel Profile.user <=> User.profile (profiles.user_id -> users.id);",
            |b| {
                assert!(b.diags.is_empty());
                assert!(matches!(
                    b.structs
                        .iter()
                        .flat_map(|s| s.fields.iter())
                        .find(|f| matches!(f, Field::Ref { name, .. } if name == "profile")),
                    Some(Field::Ref {
                        optional: true,
                        owning: true,
                        ..
                    })
                ));
            },
        );
    }

    #[test]
    fn owning_one_to_one_optional_backref_rejected() {
        stage_relations(
            "root users: User; struct User { profile: ?Profile } struct Profile { user: &?User } \
             rel Profile.user <=> User.profile (profiles.user_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0014"]);
            },
        );
    }

    #[test]
    fn non_owning_one_to_one_required_ref_rejected() {
        stage_relations(
            "root users: User; root profiles: Profile; \
             struct User { profile: &Profile } struct Profile { user: &User } \
             rel Profile.user <-> User.profile (profiles.user_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0014", "SV0014"]);
            },
        );
    }

    #[test]
    fn owning_many_to_one_optional_backref_rejected() {
        stage_relations(
            "root users: User; struct User { orders: List<Order> } struct Order { user: &?User } \
             rel Order.user <<=> User.orders (orders.user_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0014"]);
            },
        );
    }

    #[test]
    fn non_owning_many_to_one_required_ref_rejected() {
        stage_relations(
            "root images: Image; root messages: Message; \
             struct Image { messages: &List<Message> } struct Message { image: &Image } \
             rel Message.image <<-> Image.messages (messages.image_id -> images.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0014"]);
            },
        );
    }

    #[test]
    fn self_owning_one_to_one_rejected() {
        stage_relations(
            "root users: User; struct User { a: &?User, b: &?User } \
             rel User.a <=> User.b (users.a_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0026"]);
                assert!(b.relations.is_empty());
            },
        );
    }

    #[test]
    fn self_owning_many_to_one_rejected() {
        stage_relations(
            "root users: User; struct User { manager: &?User, subordinates: &List<User> } \
             rel User.manager <<=> User.subordinates (users.manager_id -> users.id);",
            |b| {
                assert_eq!(codes(&b.diags), vec!["SV0026"]);
                assert!(b.relations.is_empty());
            },
        );
    }
}
