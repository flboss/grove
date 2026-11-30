use std::collections::HashSet;
use std::rc::Rc;

use grove_query::{TypedExpr, TypedProjectionItem};
use grove_types::Spanned;

use super::{EvalCtx, eval};
use crate::error::ExecError;
use crate::eval::data::{
    collect_owning_refs_in, prefetch_owning, resolve_base_link, resolve_projection_refs,
};
use crate::value::Val;

pub(super) fn eval_tuple(elements: &[TypedExpr], ctx: &mut EvalCtx<'_>) -> Result<Val, ExecError> {
    let mut items = Vec::with_capacity(elements.len());
    for element in elements {
        items.push(eval(element, ctx)?);
    }
    Ok(Val::Tuple(items))
}

pub(super) fn eval_array(elements: &[TypedExpr], ctx: &mut EvalCtx<'_>) -> Result<Val, ExecError> {
    let mut items = Vec::with_capacity(elements.len());
    for element in elements {
        items.push(eval(element, ctx)?);
    }
    Ok(Val::list(items))
}

pub(super) fn eval_struct(
    fields: &[(Spanned<String>, TypedExpr)],
    ctx: &mut EvalCtx<'_>,
) -> Result<Val, ExecError> {
    let mut record = Vec::with_capacity(fields.len());
    for (name, value) in fields {
        let value = eval(value, ctx)?;
        record.push((ctx.interner.intern(&name.value), value));
    }
    resolve_projection_refs(ctx, Val::record(record))
}

pub(super) fn eval_projection(
    base: &TypedExpr,
    items: &[TypedProjectionItem],
    ctx: &mut EvalCtx<'_>,
) -> Result<Val, ExecError> {
    let base = eval(base, ctx)?;
    let mut base = resolve_base_link(ctx, base)?;
    let mut fields = HashSet::new();
    for item in items {
        collect_owning_refs_in(
            &item.value,
            ctx.schema,
            ctx.plan.prefetch_skip(),
            &mut fields,
        );
    }
    prefetch_owning(ctx, std::slice::from_mut(&mut base), &fields)?;
    match base {
        Val::Record(record) => {
            let projected = project_record(record, items, ctx)?;
            resolve_projection_refs(ctx, projected)
        }
        Val::List(rows) => {
            let mut projected = Vec::with_capacity(rows.len());
            for row in rows {
                match row {
                    Val::Record(record) => projected.push(project_record(record, items, ctx)?),
                    Val::None => projected.push(Val::None),
                    other => {
                        return Err(ExecError::Internal {
                            message: format!("projection over non-record list element: {other}"),
                        });
                    }
                }
            }
            resolve_projection_refs(ctx, Val::list(projected))
        }
        other => Err(ExecError::Internal {
            message: format!("projection over non-record value: {other}"),
        }),
    }
}

fn project_record(
    record: impl IntoIterator<Item = (Rc<str>, Val)>,
    items: &[TypedProjectionItem],
    ctx: &mut EvalCtx<'_>,
) -> Result<Val, ExecError> {
    let scope = record
        .into_iter()
        .map(|(name, value)| (ctx.interner.intern(name.as_ref()), value))
        .collect();
    ctx.env.push_scope(scope);
    let mut projected = Vec::with_capacity(items.len());
    for item in items {
        let value = eval(&item.value, ctx)?;
        projected.push((ctx.interner.intern(&item.alias.value), value));
    }
    ctx.env.pop_scope();
    Ok(Val::record(projected))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::harness::*;

    #[test]
    fn projection_ref_items_resolved() {
        match run_seeded("users { m = manager }") {
            Ok(Val::List(rows)) => {
                assert_eq!(rows.len(), 5);
                let Val::Record(first) = &rows[0] else {
                    panic!("expected record");
                };
                match first.iter().find(|(name, _)| name.as_ref() == "m") {
                    Some((_, Val::Some(manager))) => {
                        let Val::Record(manager) = manager.as_ref() else {
                            panic!("expected manager record");
                        };
                        assert!(manager.iter().any(|(name, value)| {
                            name.as_ref() == "name" && *value == str("Bob")
                        }));
                        assert!(manager.iter().any(|(name, value)| {
                            name.as_ref() == "manager" && matches!(value, Val::Ref { .. })
                        }));
                    }
                    got => panic!("expected some(manager), got {got:?}"),
                }
                let Val::Record(second) = &rows[1] else {
                    panic!("expected record");
                };
                assert!(
                    second.iter().any(|(name, value)| {
                        name.as_ref() == "m" && matches!(value, Val::None)
                    })
                );
            }
            got => panic!("expected projected users, got {got:?}"),
        }
    }

    #[test]
    fn projection_refs_batched_shared_mixed() {
        match run_seeded("users { m = manager, ms = manager, o = orders }") {
            Ok(Val::List(rows)) => {
                assert_eq!(rows.len(), 5);
                let Val::Record(first) = &rows[0] else {
                    panic!("expected record");
                };
                assert_eq!(first.len(), 3);
                let manager = |field: &str| match first.iter().find(|(n, _)| n.as_ref() == field) {
                    Some((_, Val::Some(m))) => match m.as_ref() {
                        Val::Record(m) => m
                            .iter()
                            .find(|(n, _)| n.as_ref() == "name")
                            .map(|(_, v)| v.clone()),
                        other => panic!("expected manager record, got {other}"),
                    },
                    got => panic!("expected some(manager) for {field}, got {got:?}"),
                };
                assert_eq!(manager("m"), manager("ms"));
                assert_eq!(manager("m"), Some(str("Bob")));
                match first.iter().find(|(name, _)| name.as_ref() == "o") {
                    Some((_, Val::List(orders))) => assert_eq!(orders.len(), 2),
                    got => panic!("expected orders list, got {got:?}"),
                }
            }
            got => panic!("expected projected users, got {got:?}"),
        }
    }

    #[test]
    fn projection_chained_refs_resolved() {
        match run_seeded("users { m = manager } { m }") {
            Ok(Val::List(rows)) => {
                assert_eq!(rows.len(), 5);
                match &rows[0] {
                    Val::Record(outer) => match outer.fields.as_slice() {
                        [(name, Val::Some(manager))] => {
                            assert_eq!(name.as_ref(), "m");
                            let Val::Record(manager) = manager.as_ref() else {
                                panic!("expected manager record");
                            };
                            assert!(manager.iter().any(|(name, value)| {
                                name.as_ref() == "name" && *value == str("Bob")
                            }));
                            assert!(manager.iter().any(|(name, value)| {
                                name.as_ref() == "manager" && matches!(value, Val::Ref { .. })
                            }));
                        }
                        other => panic!("expected single m item, got {other:?}"),
                    },
                    other => panic!("expected record, got {other}"),
                }
            }
            got => panic!("expected projected users, got {got:?}"),
        }
    }

    #[test]
    fn projection_untouched_nested_refs_unresolved() {
        match run_seeded("users { orders }") {
            Ok(Val::List(rows)) => {
                assert_eq!(rows.len(), 5);
                let Val::Record(first) = &rows[0] else {
                    panic!("expected record");
                };
                match first.iter().find(|(name, _)| name.as_ref() == "orders") {
                    Some((_, Val::List(orders))) => {
                        assert_eq!(orders.len(), 2);
                        for order in orders {
                            let Val::Record(order) = order else {
                                panic!("expected order record, got {order}");
                            };
                            assert!(order.iter().any(|(name, value)| {
                                name.as_ref() == "user" && matches!(value, Val::Ref { .. })
                            }));
                        }
                    }
                    got => panic!("expected orders list, got {got:?}"),
                }
                let Val::Record(fifth) = &rows[4] else {
                    panic!("expected record");
                };
                assert!(fifth.iter().any(|(name, value)| {
                    name.as_ref() == "orders"
                        && matches!(value, Val::List(items) if items.is_empty())
                }));
            }
            got => panic!("expected projected users, got {got:?}"),
        }
    }

    #[test]
    fn projection_nested_levels_refs_resolved() {
        match run_seeded("users { m = manager, o = orders { amount } }") {
            Ok(Val::List(rows)) => {
                assert_eq!(rows.len(), 5);
                let Val::Record(first) = &rows[0] else {
                    panic!("expected record");
                };
                assert!(first.iter().any(|(name, value)| {
                    name.as_ref() == "m" && matches!(value, Val::Some(_))
                }));
                match first.iter().find(|(name, _)| name.as_ref() == "o") {
                    Some((_, Val::List(orders))) => {
                        assert_eq!(orders.len(), 2);
                        for order in orders {
                            let Val::Record(order) = order else {
                                panic!("expected order record, got {order}");
                            };
                            assert_eq!(order.len(), 1);
                        }
                    }
                    got => panic!("expected orders list, got {got:?}"),
                }
            }
            got => panic!("expected projected users, got {got:?}"),
        }
    }

    #[test]
    fn projection_struct_literal_refs_resolved() {
        match run_seeded("users { s = { m = manager, n = name } }") {
            Ok(Val::List(rows)) => {
                assert_eq!(rows.len(), 5);
                let Val::Record(first) = &rows[0] else {
                    panic!("expected record");
                };
                match first.iter().find(|(name, _)| name.as_ref() == "s") {
                    Some((_, Val::Record(nested))) => {
                        assert_eq!(nested.len(), 2);
                        assert!(
                            nested.iter().any(|(name, value)| {
                                name.as_ref() == "n" && *value == str("Ada")
                            })
                        );
                        assert!(nested.iter().any(|(name, value)| {
                            name.as_ref() == "m" && matches!(value, Val::Some(_))
                        }));
                    }
                    got => panic!("expected nested record, got {got:?}"),
                }
            }
            got => panic!("expected projected users, got {got:?}"),
        }
    }

    #[test]
    fn projection_self_ref_chain_resolved() {
        match run_seeded("users { s = subordinates { m = manager } }") {
            Ok(Val::List(rows)) => {
                assert_eq!(rows.len(), 5);
                let Val::Record(second) = &rows[1] else {
                    panic!("expected record");
                };
                match second.iter().find(|(name, _)| name.as_ref() == "s") {
                    Some((_, Val::List(subs))) => {
                        assert_eq!(subs.len(), 2);
                        for sub in subs {
                            let Val::Record(sub) = sub else {
                                panic!("expected subordinate record, got {sub}");
                            };
                            match sub.iter().find(|(name, _)| name.as_ref() == "m") {
                                Some((_, Val::Some(manager))) => {
                                    let Val::Record(manager) = manager.as_ref() else {
                                        panic!("expected manager record");
                                    };
                                    assert!(manager.iter().any(|(name, value)| {
                                        name.as_ref() == "name" && *value == str("Bob")
                                    }));
                                }
                                got => panic!("expected some(manager), got {got:?}"),
                            }
                        }
                    }
                    got => panic!("expected subordinates list, got {got:?}"),
                }
                let Val::Record(fifth) = &rows[4] else {
                    panic!("expected record");
                };
                assert!(fifth.iter().any(|(name, value)| {
                    name.as_ref() == "s" && matches!(value, Val::List(items) if items.is_empty())
                }));
            }
            got => panic!("expected projected users, got {got:?}"),
        }
    }

    #[test]
    fn projection_m2m() {
        match run_seeded("roles { u = users }") {
            Ok(Val::List(rows)) => {
                assert_eq!(rows.len(), 2);
                let Val::Record(admin) = &rows[0] else {
                    panic!("expected record");
                };
                match admin.iter().find(|(name, _)| name.as_ref() == "u") {
                    Some((_, Val::List(users))) => {
                        assert_eq!(users.len(), 1);
                        let Val::Record(user) = &users[0] else {
                            panic!("expected user record");
                        };
                        assert!(user.iter().any(|(name, value)| {
                            name.as_ref() == "name" && *value == str("Ada")
                        }));
                    }
                    got => panic!("expected users list, got {got:?}"),
                }
                let Val::Record(editor) = &rows[1] else {
                    panic!("expected record");
                };
                match editor.iter().find(|(name, _)| name.as_ref() == "u") {
                    Some((_, Val::List(users))) => assert_eq!(users.len(), 3),
                    got => panic!("expected users list, got {got:?}"),
                }
            }
            got => panic!("expected projected roles, got {got:?}"),
        }
    }

    #[test]
    fn projection_flat_fields() {
        assert_eq!(
            run_seeded("roles { name }"),
            Ok(Val::list(vec![
                rec(vec![("name", str("admin"))]),
                rec(vec![("name", str("editor"))]),
            ]))
        );
    }

    #[test]
    fn projection_spread_struct_literal_aliases() {
        assert_eq!(
            run_src("{ a = 1, b = 2, c = 3 } { b, ... }"),
            Ok(rec(vec![("b", int(2)), ("a", int(1)), ("c", int(3))]))
        );
        assert_eq!(
            run_src("{ a = 1, b = 2 } { x = a, ... }"),
            Ok(rec(vec![("x", int(1)), ("a", int(1)), ("b", int(2)),]))
        );
        assert_eq!(
            run_src("{ a = 1, b = 2 } { a = 9, ... }"),
            Ok(rec(vec![("a", int(9)), ("b", int(2))]))
        );
        assert_eq!(
            run_src("[{ a = 1, b = 2 }, { a = 3, b = 4 }] { a, ... }"),
            Ok(Val::list(vec![
                rec(vec![("a", int(1)), ("b", int(2))]),
                rec(vec![("a", int(3)), ("b", int(4))]),
            ]))
        );
        assert_eq!(
            run_src("{ a = 1, b = 2, c = 3 } { ..., b }"),
            Ok(rec(vec![("a", int(1)), ("c", int(3)), ("b", int(2)),]))
        );
        assert_eq!(
            run_src("{ a = 1, b = 2, c = 3 } { a, ..., c }"),
            Ok(rec(vec![("a", int(1)), ("b", int(2)), ("c", int(3)),]))
        );
        assert_eq!(
            run_src("{ a = 1, b = 2 } { x = a, ..., y = b }"),
            Ok(rec(vec![
                ("x", int(1)),
                ("a", int(1)),
                ("b", int(2)),
                ("y", int(2)),
            ]))
        );
    }

    #[test]
    fn projection_spread_nested_projection() {
        assert_eq!(
            run_src("{ inner = { a = 1, b = 2 } { ... }, c = 3 } { c, ... }"),
            Ok(rec(vec![
                ("c", int(3)),
                ("inner", rec(vec![("a", int(1)), ("b", int(2))])),
            ]))
        );
    }

    #[test]
    fn projection_spread_refs_resolved() {
        let Ok(Val::Record(fields)) = run_seeded("users.first().unwrap() { ... }") else {
            panic!("expected a projected user record");
        };
        let manager = fields
            .iter()
            .find(|(name, _)| name.as_ref() == "manager")
            .map(|(_, value)| value)
            .expect("spread should include manager");
        let Val::Some(manager) = manager else {
            panic!("expected manager to resolve, got {manager:?}");
        };
        let Val::Record(manager) = manager.as_ref() else {
            panic!("expected manager record");
        };
        assert!(
            manager
                .iter()
                .any(|(name, value)| { name.as_ref() == "name" && *value == str("Bob") })
        );

        let profile = fields
            .iter()
            .find(|(name, _)| name.as_ref() == "profile")
            .map(|(_, value)| value)
            .expect("spread should include profile");
        let Val::Some(profile) = profile else {
            panic!("expected profile to resolve, got {profile:?}");
        };
        let Val::Record(profile) = profile.as_ref() else {
            panic!("expected profile record");
        };
        assert!(
            profile
                .iter()
                .any(|(name, value)| { name.as_ref() == "bio" && *value == str("AdaBio") })
        );
    }

    #[test]
    fn projection_alias() {
        match run_seeded("users { n = name, id }") {
            Ok(Val::List(rows)) => {
                assert_eq!(rows.len(), 5);
                for row in &rows {
                    let Val::Record(fields) = row else {
                        panic!("expected record, got {row}");
                    };
                    assert_eq!(fields.len(), 2);
                    assert_eq!(fields[0].0.as_ref(), "n");
                    assert_eq!(fields[1].0.as_ref(), "id");
                }
                let Val::Record(first) = &rows[0] else {
                    panic!("expected record");
                };
                assert_eq!(first[0].1, str("Ada"));
                assert_eq!(first[1].1, int(1));
            }
            got => panic!("expected user rows, got {got:?}"),
        }
    }

    #[test]
    fn projection_chained() {
        assert_eq!(
            run_seeded("users { name } { name }"),
            Ok(Val::list(vec![
                rec(vec![("name", str("Ada"))]),
                rec(vec![("name", str("Bob"))]),
                rec(vec![("name", str("Cyd"))]),
                rec(vec![("name", str("Dan"))]),
                rec(vec![("name", str("Eli"))]),
            ]))
        );
    }

    #[test]
    fn projection_struct_literal() {
        assert_eq!(
            run_src("{ a = 1, b = 2 } { b }"),
            Ok(rec(vec![("b", int(2))]))
        );
    }

    #[test]
    fn projection_let_field_access() {
        assert_eq!(
            run_seeded("let u = users; u.name"),
            Ok(Val::list(vec![
                str("Ada"),
                str("Bob"),
                str("Cyd"),
                str("Dan"),
                str("Eli"),
            ]))
        );
        assert_eq!(
            run_seeded("let r = roles { name }; r.name"),
            Ok(Val::list(vec![str("admin"), str("editor")]))
        );
    }

    #[test]
    fn eval_tuple_literal() {
        assert_eq!(
            run_src("(1, \"hi\")"),
            Ok(Val::Tuple(vec![int(1), str("hi")]))
        );
        assert_eq!(
            run_src("(1, (2, 3))"),
            Ok(Val::Tuple(vec![int(1), Val::Tuple(vec![int(2), int(3)])]))
        );
        assert_eq!(
            run_src("let x = 1; (x, x)"),
            Ok(Val::Tuple(vec![int(1), int(1)]))
        );
        assert_eq!(
            run_src("if true { (1, 2) } else { (3, 4) }"),
            Ok(Val::Tuple(vec![int(1), int(2)]))
        );
    }

    #[test]
    fn eval_array_literal() {
        assert_eq!(
            run_src("[1, 2, 3]"),
            Ok(Val::list(vec![int(1), int(2), int(3)]))
        );
        assert_eq!(
            run_src("[[1], [2]]"),
            Ok(Val::list(vec![
                Val::list(vec![int(1)]),
                Val::list(vec![int(2)])
            ]))
        );
        assert_eq!(run_src("[1 + 1, 3]"), Ok(Val::list(vec![int(2), int(3)])));
        assert_eq!(
            run_src("let x = 1; [x, x]"),
            Ok(Val::list(vec![int(1), int(1)]))
        );
    }

    #[test]
    fn eval_struct_literal() {
        assert_eq!(
            run_src("{name = \"Alice\", age = 30}"),
            Ok(rec(vec![("name", str("Alice")), ("age", int(30))]))
        );
        assert_eq!(run_src("let x = 1; {a = x}"), Ok(rec(vec![("a", int(1))])));
        assert_eq!(
            run_src("{a = {b = 1}}"),
            Ok(rec(vec![("a", rec(vec![("b", int(1))]))]))
        );
        assert_eq!(
            run_src("{a = [1, 2]}"),
            Ok(rec(vec![("a", Val::list(vec![int(1), int(2)]))]))
        );
    }
}
