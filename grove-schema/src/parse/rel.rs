use crate::ast::{ColumnRef, FkMapping, JoinColumn, Relation, RelationEndpoint, RelationKind};
use crate::error::SchemaSyntaxError;
use crate::token::TokenKind;
use grove_types::{Span, Spanned};

use super::{PResult, Parser};

impl<'src> Parser<'src> {
    pub(super) fn parse_rel(&mut self) -> PResult<Relation> {
        let left = self.parse_endpoint()?;
        let kind = self.parse_kind()?;
        let right = self.parse_endpoint()?;

        let fk = if self.peek().value == TokenKind::Via {
            self.advance();
            self.parse_fk_indirect()?
        } else {
            self.parse_fk_direct()?
        };

        self.expect_or_sync(TokenKind::Semicolon, |span| {
            SchemaSyntaxError::ExpectedRelSemicolon { span }
        })?;

        Ok(Relation {
            left,
            kind,
            right,
            fk,
        })
    }

    fn parse_endpoint(&mut self) -> PResult<RelationEndpoint> {
        let struct_name = self
            .expect_ident_or_sync(|span| SchemaSyntaxError::ExpectedRelEndpointStruct { span })?;
        self.expect_or_sync(TokenKind::Dot, |span| {
            SchemaSyntaxError::ExpectedRelEndpointDot { span }
        })?;
        let field_name =
            self.expect_ident_or_sync(|span| SchemaSyntaxError::ExpectedRelEndpointField { span })?;
        Ok(RelationEndpoint {
            struct_name,
            field_name,
        })
    }

    fn parse_kind(&mut self) -> PResult<Spanned<RelationKind>> {
        let token = self.advance();
        let kind = match token.value {
            TokenKind::OneToOneNonOwning => RelationKind::OneToOne { owning: false },
            TokenKind::OneToOneOwning => RelationKind::OneToOne { owning: true },
            TokenKind::ManyToOneNonOwning => RelationKind::ManyToOne { owning: false },
            TokenKind::ManyToOneOwning => RelationKind::ManyToOne { owning: true },
            TokenKind::ManyToMany => RelationKind::ManyToMany,
            _ => {
                self.emit_error(SchemaSyntaxError::ExpectedRelArrow { span: token.span });
                self.sync_to_statement_boundary();
                return Err(());
            }
        };
        Ok(token.map(|_| kind))
    }

    fn parse_fk_direct(&mut self) -> PResult<FkMapping> {
        self.expect_or_sync(TokenKind::LParen, |span| {
            SchemaSyntaxError::ExpectedRelLParen { span }
        })?;

        let fk = self.parse_column_ref(
            |span| SchemaSyntaxError::ExpectedRelLinkTable { span },
            |span| SchemaSyntaxError::ExpectedRelLinkDot { span },
            |span| SchemaSyntaxError::ExpectedRelLinkColumn { span },
        )?;

        self.expect_or_sync(TokenKind::Arrow, |span| {
            SchemaSyntaxError::ExpectedRelLinkArrow { span }
        })?;

        let pk = self.parse_column_ref(
            |span| SchemaSyntaxError::ExpectedRelPKTable { span },
            |span| SchemaSyntaxError::ExpectedRelPKDot { span },
            |span| SchemaSyntaxError::ExpectedRelPKColumn { span },
        )?;

        self.expect_or_sync(TokenKind::RParen, |span| {
            SchemaSyntaxError::ExpectedRelRParen { span }
        })?;

        Ok(FkMapping::Direct { fk, pk })
    }

    fn parse_fk_indirect(&mut self) -> PResult<FkMapping> {
        let join_table =
            self.expect_ident_or_sync(|span| SchemaSyntaxError::ExpectedRelViaTable { span })?;

        self.expect_or_sync(TokenKind::LBracket, |span| {
            SchemaSyntaxError::ExpectedRelViaLBracket { span }
        })?;

        let left = self.parse_join_table_column()?;

        self.expect_or_sync(TokenKind::Comma, |span| {
            SchemaSyntaxError::ExpectedRelViaCommaOrRBracket { span }
        })?;

        let right = self.parse_join_table_column()?;

        self.expect_or_sync(TokenKind::RBracket, |span| {
            SchemaSyntaxError::ExpectedRelViaCommaOrRBracket { span }
        })?;

        Ok(FkMapping::Indirect {
            join_table,
            left,
            right,
        })
    }

    fn parse_join_table_column(&mut self) -> PResult<JoinColumn> {
        let join_col =
            self.expect_ident_or_sync(|span| SchemaSyntaxError::ExpectedRelViaColumn { span })?;

        self.expect_or_sync(TokenKind::Arrow, |span| {
            SchemaSyntaxError::ExpectedRelViaArrow { span }
        })?;

        let target = self.parse_column_ref(
            |span| SchemaSyntaxError::ExpectedRelViaTargetTable { span },
            |span| SchemaSyntaxError::ExpectedRelViaTargetDot { span },
            |span| SchemaSyntaxError::ExpectedRelViaTargetColumn { span },
        )?;

        Ok(JoinColumn { join_col, target })
    }

    fn parse_column_ref(
        &mut self,
        table_err: impl FnOnce(Span) -> SchemaSyntaxError,
        dot_err: impl FnOnce(Span) -> SchemaSyntaxError,
        col_err: impl FnOnce(Span) -> SchemaSyntaxError,
    ) -> PResult<ColumnRef> {
        let table = self.expect_ident_or_sync(table_err)?;
        self.expect_or_sync(TokenKind::Dot, dot_err)?;
        let col = self.expect_ident_or_sync(col_err)?;
        Ok(ColumnRef { table, col })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::tests::codes;
    use crate::parse_schema;

    #[test]
    fn rel_one_to_one() {
        let (schema, diags) =
            parse_schema("rel Profile.user <=> User.profile (profiles.user_id -> users.id);");
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        let rel = &schema.unwrap().relations[0];
        assert_eq!(rel.left.struct_name.value, "Profile");
        assert_eq!(rel.left.field_name.value, "user");
        assert_eq!(rel.kind.value, RelationKind::OneToOne { owning: true });
        assert_eq!(rel.right.struct_name.value, "User");
        assert_eq!(rel.right.field_name.value, "profile");
        match &rel.fk {
            FkMapping::Direct { fk, pk } => {
                assert_eq!(fk.table.value, "profiles");
                assert_eq!(fk.col.value, "user_id");
                assert_eq!(pk.table.value, "users");
                assert_eq!(pk.col.value, "id");
            }
            _ => panic!("expected Direct FK mapping"),
        }
    }

    #[test]
    fn rel_many_to_one() {
        let (schema, diags) =
            parse_schema("rel Order.user <<=> User.orders (orders.user_id -> users.id);");
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        let rel = &schema.unwrap().relations[0];
        assert_eq!(rel.left.struct_name.value, "Order");
        assert_eq!(rel.kind.value, RelationKind::ManyToOne { owning: true });
        assert_eq!(rel.right.struct_name.value, "User");
        match &rel.fk {
            FkMapping::Direct { fk, pk } => {
                assert_eq!(fk.table.value, "orders");
                assert_eq!(fk.col.value, "user_id");
                assert_eq!(pk.col.value, "id");
            }
            _ => panic!("expected Direct FK mapping"),
        }
    }

    #[test]
    fn rel_many_to_many() {
        let (schema, diags) = parse_schema(
            "rel Role.users <<->> User.roles via user_roles[role_id -> roles.id, user_id -> users.id];",
        );
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        let rel = &schema.unwrap().relations[0];
        assert_eq!(rel.left.struct_name.value, "Role");
        assert_eq!(rel.kind.value, RelationKind::ManyToMany);
        assert_eq!(rel.right.struct_name.value, "User");
        match &rel.fk {
            FkMapping::Indirect {
                join_table,
                left,
                right,
            } => {
                assert_eq!(join_table.value, "user_roles");
                assert_eq!(left.join_col.value, "role_id");
                assert_eq!(left.target.table.value, "roles");
                assert_eq!(left.target.col.value, "id");
                assert_eq!(right.join_col.value, "user_id");
                assert_eq!(right.target.table.value, "users");
                assert_eq!(right.target.col.value, "id");
            }
            _ => panic!("expected Indirect FK mapping"),
        }
    }

    #[test]
    fn rel_self_reference() {
        let (schema, diags) =
            parse_schema("rel User.manager <<-> User.subordinates (users.manager_id -> users.id);");
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        let rel = &schema.unwrap().relations[0];
        assert_eq!(rel.left.struct_name.value, "User");
        assert_eq!(rel.kind.value, RelationKind::ManyToOne { owning: false });
        assert_eq!(rel.right.struct_name.value, "User");
        assert_eq!(rel.right.field_name.value, "subordinates");
    }

    #[test]
    fn rel_missing_endpoint_struct() {
        let (_, diags) = parse_schema("rel .user <-> User.profile (profiles.user_id -> users.id);");
        assert_eq!(codes(&diags), vec!["SP0041"]);
    }

    #[test]
    fn rel_missing_endpoint_dot() {
        let (_, diags) = parse_schema("rel X <-> Y.y (a.a -> b.b);");
        assert_eq!(codes(&diags), vec!["SP0042"]);
    }

    #[test]
    fn rel_missing_endpoint_field() {
        let (_, diags) = parse_schema("rel X. <-> Y.y (a.a -> b.b);");
        assert_eq!(codes(&diags), vec!["SP0043"]);
    }

    #[test]
    fn rel_missing_arrow() {
        let (_, diags) = parse_schema("rel X.x Y.y (a.a -> b.b);");
        assert_eq!(codes(&diags), vec!["SP0044"]);
    }

    #[test]
    fn rel_missing_semicolon() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y (a.a -> b.b)");
        assert_eq!(codes(&diags), vec!["SP0045"]);
    }

    #[test]
    fn rel_missing_lparen() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y a.a -> b.b;");
        assert_eq!(codes(&diags), vec!["SP0046"]);
    }

    #[test]
    fn rel_fk_missing_table() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y (.a -> b.b);");
        assert_eq!(codes(&diags), vec!["SP0047"]);
    }

    #[test]
    fn rel_fk_missing_dot() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y (ab -> b.b);");
        assert_eq!(codes(&diags), vec!["SP0048"]);
    }

    #[test]
    fn rel_fk_missing_column() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y (a. -> b.b);");
        assert_eq!(codes(&diags), vec!["SP0049"]);
    }

    #[test]
    fn rel_fk_missing_arrow() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y (a.a b.b);");
        assert_eq!(codes(&diags), vec!["SP0050"]);
    }

    #[test]
    fn rel_pk_missing_table() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y (a.a -> .b);");
        assert_eq!(codes(&diags), vec!["SP0051"]);
    }

    #[test]
    fn rel_pk_missing_dot() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y (a.a -> bb);");
        assert_eq!(codes(&diags), vec!["SP0052"]);
    }

    #[test]
    fn rel_pk_missing_column() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y (a.a -> b.);");
        assert_eq!(codes(&diags), vec!["SP0053"]);
    }

    #[test]
    fn rel_fk_missing_rparen() {
        let (_, diags) = parse_schema("rel X.x <-> Y.y (a.a -> b.b");
        assert_eq!(codes(&diags), vec!["SP0054"]);
    }

    #[test]
    fn rel_via_missing_join_table() {
        let (_, diags) = parse_schema("rel X.x <<->> Y.y via [a -> a.a, b -> b.b];");
        assert_eq!(codes(&diags), vec!["SP0055"]);
    }

    #[test]
    fn rel_via_missing_lbracket() {
        let (_, diags) = parse_schema("rel X.x <<->> Y.y via jt a -> a.a;");
        assert_eq!(codes(&diags), vec!["SP0056"]);
    }

    #[test]
    fn rel_via_missing_join_col() {
        let (_, diags) = parse_schema("rel X.x <<->> Y.y via jt[ -> a.a, b -> b.b];");
        assert_eq!(codes(&diags), vec!["SP0057"]);
    }

    #[test]
    fn rel_via_missing_arrow() {
        let (_, diags) = parse_schema("rel X.x <<->> Y.y via jt[a a.a, b -> b.b];");
        assert_eq!(codes(&diags), vec!["SP0058"]);
    }

    #[test]
    fn rel_via_missing_target_table() {
        let (_, diags) = parse_schema("rel X.x <<->> Y.y via jt[a -> .a, b -> b.b];");
        assert_eq!(codes(&diags), vec!["SP0059"]);
    }

    #[test]
    fn rel_via_missing_target_dot() {
        let (_, diags) = parse_schema("rel X.x <<->> Y.y via jt[a -> aa, b -> b.b];");
        assert_eq!(codes(&diags), vec!["SP0060"]);
    }

    #[test]
    fn rel_via_missing_target_column() {
        let (_, diags) = parse_schema("rel X.x <<->> Y.y via jt[a -> a., b -> b.b];");
        assert_eq!(codes(&diags), vec!["SP0061"]);
    }

    #[test]
    fn rel_via_missing_comma_or_rbracket() {
        let (_, diags) = parse_schema("rel X.x <<->> Y.y via jt[a -> a.a b -> b.b];");
        assert_eq!(codes(&diags), vec!["SP0062"]);
    }
}
