mod filter;
mod list;
mod map;
mod optional;
mod reduce;
mod scalar;
mod scope;
mod sort;

use grove_query::methods::{self, MethodId};
use grove_query::{TypedExpr, TypedExprKind, TypedMethodArg};

use self::filter::eval_filter;
use self::list::{
    eval_list_all, eval_list_any, eval_list_compact, eval_list_contains, eval_list_extend,
    eval_list_find, eval_list_flatten, eval_list_group_by, eval_list_is_unique, eval_list_join,
    eval_list_len, eval_list_reverse, eval_list_slice, eval_list_transpose, eval_list_unique,
    eval_list_unique_over,
};
use self::map::{eval_list_map, eval_optional_map};
use self::optional::{OptMethodKind, eval_optional, eval_optional_flatten};
use self::reduce::{KeyedReduceKind, ReduceKind, eval_reduce, eval_reduce_over};
use self::scalar::{eval_scalar_method, eval_string_split};
use self::sort::{SortKind, eval_sort};
use crate::error::ExecError;
use crate::eval::data::resolve_base_link;
use crate::eval::{EvalCtx, eval};
use crate::pushdown::RuntimeRewrite;
use crate::value::{Scalar, Val, rewrap_optional, unwrap_optional_depth};

pub(super) use scope::{pop_element_scope, pop_map_scope, push_element_scope, push_map_scope};

pub(super) fn eval_method(expr: &TypedExpr, ctx: &mut EvalCtx<'_>) -> Result<Val, ExecError> {
    let TypedExprKind::Method {
        method,
        base,
        name,
        args,
        opt_depth,
    } = &expr.kind
    else {
        unreachable!("eval_method called on a non-method expression");
    };
    let method = *method;
    let opt_depth = *opt_depth;
    let node = expr.id;
    let span = expr.span;
    let name = name.value.as_str();
    let base = eval(base, ctx)?;
    let base = resolve_base_link(ctx, base)?;
    let (base, peeled) = unwrap_optional_depth(base, opt_depth)?;
    if peeled < opt_depth {
        return Ok(rewrap_optional(peeled, Val::None));
    }
    if let Some(rewrite) = ctx.plan.rewrite_plan(node)
        && ctx.applied_triggers.contains(&rewrite.trigger)
    {
        match rewrite.rewrite {
            RuntimeRewrite::Skip
                if matches!(
                    method,
                    MethodId::ListTake
                        | MethodId::ListSkip
                        | MethodId::ListSortAsc
                        | MethodId::ListSortDesc
                        | MethodId::ListSortAscOver
                        | MethodId::ListSortDescOver
                        | MethodId::ListReverse
                        | MethodId::ListTakeBack
                        | MethodId::ListSkipBack
                ) =>
            {
                return Ok(rewrap_optional(opt_depth, base));
            }
            RuntimeRewrite::First if matches!(method, MethodId::ListNth | MethodId::ListFind) => {
                return Ok(rewrap_optional(
                    opt_depth,
                    eval_list_slice(MethodId::ListFirst, base, &[], span)?,
                ));
            }
            RuntimeRewrite::ReverseOutput => {
                return Ok(rewrap_optional(opt_depth, eval_list_reverse(base)?));
            }
            RuntimeRewrite::NonEmpty if method == MethodId::ListAny => {
                return Ok(rewrap_optional(
                    opt_depth,
                    Val::Scalar(Scalar::Bool(!list_is_empty(&base)?)),
                ));
            }
            RuntimeRewrite::Empty if method == MethodId::ListAll => {
                return Ok(rewrap_optional(
                    opt_depth,
                    Val::Scalar(Scalar::Bool(list_is_empty(&base)?)),
                ));
            }
            _ => {}
        }
    }

    let result = match method {
        MethodId::ListSortAsc
        | MethodId::ListSortDesc
        | MethodId::ListSortAscOver
        | MethodId::ListSortDescOver => eval_sort(
            SortKind::from_method(method).expect("sort method id has a sort kind"),
            base,
            args,
            ctx,
            span,
        ),
        MethodId::ListFilter => eval_filter(base, args, ctx),
        MethodId::ListMap => eval_list_map(base, args, ctx),
        MethodId::ListUnique => eval_list_unique(base),
        MethodId::ListUniqueOver => eval_list_unique_over(base, args, ctx),
        MethodId::ListGroupBy => eval_list_group_by(base, args, ctx),
        MethodId::ListIsUnique => eval_list_is_unique(base),
        MethodId::ListJoin => eval_list_join(base, &eval_args(args, ctx)?),
        MethodId::ListCompact => eval_list_compact(base),
        MethodId::ListTranspose => eval_list_transpose(base),
        MethodId::ListReverse => eval_list_reverse(base),
        MethodId::ListAny => eval_list_any(base, args, ctx),
        MethodId::ListAll => eval_list_all(base, args, ctx),
        MethodId::ListFind => eval_list_find(base, args, ctx),
        MethodId::ListSum | MethodId::ListAvg | MethodId::ListMax | MethodId::ListMin => {
            eval_reduce(
                ReduceKind::from_method(method).expect("reduce method id has a reduce kind"),
                base,
                ctx,
                span,
            )
        }
        MethodId::ListSumOver
        | MethodId::ListAvgOver
        | MethodId::ListMaxBy
        | MethodId::ListMinBy => eval_reduce_over(
            KeyedReduceKind::from_method(method).expect("reduce method id has a keyed reduce kind"),
            base,
            args,
            ctx,
            span,
        ),
        MethodId::OptionalIsSome
        | MethodId::OptionalIsNone
        | MethodId::OptionalUnwrap
        | MethodId::OptionalUnwrapOr => eval_optional(
            OptMethodKind::from_method(method).expect("optional method id has an optional kind"),
            base,
            args,
            ctx,
            span,
        ),
        MethodId::OptionalMap => eval_optional_map(base, args, ctx),
        MethodId::OptionalFlatten => eval_optional_flatten(base),
        MethodId::ListFlatten => eval_list_flatten(base),
        MethodId::ListExtend => eval_list_extend(base, eval_args(args, ctx)?),
        MethodId::ListTake
        | MethodId::ListSkip
        | MethodId::ListFirst
        | MethodId::ListNth
        | MethodId::ListLast
        | MethodId::ListTakeBack
        | MethodId::ListSkipBack => eval_list_slice(method, base, &eval_args(args, ctx)?, span),
        MethodId::ListLen => eval_list_len(base),
        MethodId::ListContains => {
            let mut arg_vals = eval_args(args, ctx)?;
            let Some(needle) = arg_vals.pop() else {
                return Err(ExecError::Internal {
                    message: "`contains()` expects one argument".to_string(),
                });
            };
            eval_list_contains(ctx, base, needle)
        }
        MethodId::StringSplit => eval_string_split(&base, &eval_args(args, ctx)?),
        _ if methods::method(method).is_scalar_method() => {
            let arg_vals = eval_args(args, ctx)?;
            eval_scalar_method(method, name, &base, &arg_vals, &ctx.schema.config, span)
                .map(Val::Scalar)
        }
        _ => Err(ExecError::Internal {
            message: format!("unknown method `{name}`"),
        }),
    };

    Ok(rewrap_optional(opt_depth, result?))
}
fn list_is_empty(base: &Val) -> Result<bool, ExecError> {
    match base {
        Val::List(items) => Ok(items.is_empty()),
        other => Err(ExecError::Internal {
            message: format!("list rewrite applied to non-list value: {other}"),
        }),
    }
}

fn eval_args(args: &[TypedMethodArg], ctx: &mut EvalCtx<'_>) -> Result<Vec<Val>, ExecError> {
    args.iter()
        .map(|arg| eval(&arg.expr, ctx))
        .collect::<Result<Vec<_>, _>>()
}

fn method_arg<'a>(args: &'a [Val], method: &str, index: usize) -> Result<&'a Val, ExecError> {
    args.get(index).ok_or_else(|| ExecError::Internal {
        message: format!("missing argument {index} for `{method}`"),
    })
}

pub(super) fn method_string_arg<'a>(args: &'a [Val], method: &str) -> Result<&'a str, ExecError> {
    let Val::Scalar(Scalar::String(s)) = method_arg(args, method, 0)? else {
        return Err(ExecError::Internal {
            message: format!("`{method}` expects a String argument"),
        });
    };
    Ok(s.as_str())
}

pub(super) fn method_int_arg(args: &[Val], method: &str) -> Result<i64, ExecError> {
    let Val::Scalar(Scalar::Int(n)) = method_arg(args, method, 0)? else {
        return Err(ExecError::Internal {
            message: format!("`{method}` expects an Int argument"),
        });
    };
    Ok(*n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::harness::{int, run_src, some};

    #[test]
    fn eval_deep_optional_methods() {
        assert_eq!(
            run_src("some(some([1, 2]))??.map($ + 1)"),
            Ok(some(some(Val::list(vec![int(2), int(3)]))))
        );
        assert_eq!(
            run_src("some(some([1, 2]))??.filter($ > 1)"),
            Ok(some(some(Val::list(vec![int(2)]))))
        );
        assert_eq!(
            run_src("some(some([3, 1]))??.sort()"),
            Ok(some(some(Val::list(vec![int(1), int(3)]))))
        );
        assert_eq!(
            run_src("some(some(\"hi\"))??.len()"),
            Ok(some(some(int(2))))
        );
        assert_eq!(
            run_src("some(some([1, 2]))??.nth(0)"),
            Ok(some(some(some(int(1)))))
        );
        assert_eq!(
            run_src("some(some(some(1)))??.unwrap()"),
            Ok(some(some(int(1))))
        );
        assert_eq!(
            run_src("some(if true {none} else {some([1])})??.len()"),
            Ok(some(Val::None))
        );
    }
}
