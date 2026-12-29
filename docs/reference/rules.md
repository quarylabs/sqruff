# Rules

The following rules are available in this create. This list is generated from the `rules` module in the source code and can be turned on or off and configured in the config file.

## Rule Index

| Rule Code | Rule Name | Description | Core Rule |
|-----------|-----------|-------------|-----------|
| AL01 | [aliasing.table](#aliasingtable) | Implicit/explicit aliasing of table. |  |
| AL02 | [aliasing.column](#aliasingcolumn) | Implicit/explicit aliasing of columns. | ✓ |
| AL03 | [aliasing.expression](#aliasingexpression) | Column expression without alias. Use explicit `AS` clause. | ✓ |
| AL04 | [aliasing.unique.table](#aliasinguniquetable) | Table aliases should be unique within each clause. | ✓ |
| AL05 | [aliasing.unused](#aliasingunused) | Tables should not be aliased if that alias is not used. | ✓ |
| AL06 | [aliasing.length](#aliasinglength) | Identify aliases in from clause and join conditions | ✓ |
| AL07 | [aliasing.forbid](#aliasingforbid) | Avoid table aliases in from clauses and join conditions. |  |
| AL08 | [aliasing.unique.column](#aliasinguniquecolumn) | Column aliases should be unique within each clause. | ✓ |
| AL09 | [aliasing.self_alias.column](#aliasingself_aliascolumn) | Find self-aliased columns and fix them | ✓ |
| AL10 | [aliasing.required](#aliasingrequired) | Derived tables must have an alias. | ✓ |
| AM01 | [ambiguous.distinct](#ambiguousdistinct) | Ambiguous use of 'DISTINCT' in a 'SELECT' statement with 'GROUP BY'. | ✓ |
| AM02 | [ambiguous.union](#ambiguousunion) | Look for UNION keyword not immediately followed by DISTINCT or ALL | ✓ |
| AM03 | [ambiguous.order_by](#ambiguousorder_by) | Ambiguous ordering directions for columns in order by clause. |  |
| AM04 | [ambiguous.column_count](#ambiguouscolumn_count) | Outermost query should produce known number of columns. |  |
| AM05 | [ambiguous.join](#ambiguousjoin) | Join clauses should be fully qualified. |  |
| AM06 | [ambiguous.column_references](#ambiguouscolumn_references) | Inconsistent column references in 'GROUP BY/ORDER BY' clauses. | ✓ |
| AM07 | [ambiguous.set_columns](#ambiguousset_columns) | All queries in set expression should return the same number of columns. |  |
| AM08 | [ambiguous.join_condition](#ambiguousjoin_condition) | Implicit cross join detected. |  |
| AM09 | [ambiguous.order_by_limit](#ambiguousorder_by_limit) | LIMIT/OFFSET without ORDER BY. |  |
| CP01 | [capitalisation.keywords](#capitalisationkeywords) | Inconsistent capitalisation of keywords. | ✓ |
| CP02 | [capitalisation.identifiers](#capitalisationidentifiers) | Inconsistent capitalisation of unquoted identifiers. | ✓ |
| CP03 | [capitalisation.functions](#capitalisationfunctions) | Inconsistent capitalisation of function names. | ✓ |
| CP04 | [capitalisation.literals](#capitalisationliterals) | Inconsistent capitalisation of boolean/null literal. | ✓ |
| CP05 | [capitalisation.types](#capitalisationtypes) | Inconsistent capitalisation of datatypes. | ✓ |
| CV01 | [convention.not_equal](#conventionnot_equal) | Consistent usage of ``!=`` or ``<>`` for "not equal to" operator. |  |
| CV02 | [convention.coalesce](#conventioncoalesce) | Use 'COALESCE' instead of 'IFNULL' or 'NVL'. |  |
| CV03 | [convention.select_trailing_comma](#conventionselect_trailing_comma) | Trailing commas within select clause | ✓ |
| CV04 | [convention.count_rows](#conventioncount_rows) | Use consistent syntax to express "count number of rows". | ✓ |
| CV05 | [convention.is_null](#conventionis_null) | Relational operators should not be used to check for NULL values. | ✓ |
| CV06 | [convention.terminator](#conventionterminator) | Statements must end with a semi-colon. |  |
| CV07 | [convention.statement_brackets](#conventionstatement_brackets) | Top-level statements should not be wrapped in brackets. |  |
| CV08 | [convention.left_join](#conventionleft_join) | Use LEFT JOIN instead of RIGHT JOIN. |  |
| CV09 | [convention.blocked_words](#conventionblocked_words) | Block a list of configurable words from being used. |  |
| CV10 | [convention.quoted_literals](#conventionquoted_literals) | Consistent usage of preferred quotes for quoted literals. |  |
| CV11 | [convention.casting_style](#conventioncasting_style) | Enforce consistent type casting style. |  |
| CV12 | [convention.join_condition](#conventionjoin_condition) | Join conditions should use the JOIN ... ON syntax. |  |
| CV13 | [convention.last_select_star](#conventionlast_select_star) | The final SELECT of a CTE model should be `SELECT * FROM ...`. |  |
| JJ01 | [jinja.padding](#jinjapadding) | Jinja tags should have a single whitespace on either side. | ✓ |
| LT01 | [layout.spacing](#layoutspacing) | Inappropriate Spacing. | ✓ |
| LT02 | [layout.indent](#layoutindent) | Incorrect Indentation. | ✓ |
| LT03 | [layout.operators](#layoutoperators) | Operators should follow a standard for being before/after newlines. |  |
| LT04 | [layout.commas](#layoutcommas) | Leading/Trailing comma enforcement. |  |
| LT05 | [layout.long_lines](#layoutlong_lines) | Line is too long. | ✓ |
| LT06 | [layout.functions](#layoutfunctions) | Function name not immediately followed by parenthesis. | ✓ |
| LT07 | [layout.cte_bracket](#layoutcte_bracket) | 'WITH' clause closing bracket should be on a new line. | ✓ |
| LT08 | [layout.cte_newline](#layoutcte_newline) | Blank line expected but not found after CTE closing bracket. | ✓ |
| LT09 | [layout.select_targets](#layoutselect_targets) | Select targets should be on a new line unless there is only one select target. |  |
| LT10 | [layout.select_modifiers](#layoutselect_modifiers) | 'SELECT' modifiers (e.g. 'DISTINCT') must be on the same line as 'SELECT'. | ✓ |
| LT11 | [layout.set_operators](#layoutset_operators) | Set operators should be surrounded by newlines. | ✓ |
| LT12 | [layout.end_of_file](#layoutend_of_file) | Files must end with a single trailing newline. | ✓ |
| LT13 | [layout.start_of_file](#layoutstart_of_file) | Files must not begin with newlines or whitespace. |  |
| LT14 | [layout.keyword_newline](#layoutkeyword_newline) | Keyword clause newline enforcement. |  |
| LT15 | [layout.newlines](#layoutnewlines) | Too many consecutive blank lines. |  |
| OR01 | [oracle.empty_batch](#oracleempty_batch) | Remove empty batches. |  |
| PG01 | [postgres.excessive_locks](#postgresexcessive_locks) | Avoid excessive locks in PostgreSQL DDL statements. |  |
| PG02 | [postgres.not_valid_foreign_key](#postgresnot_valid_foreign_key) | Create PostgreSQL foreign keys as NOT VALID before validating separately. |  |
| RF01 | [references.from](#referencesfrom) | References cannot reference objects not present in 'FROM' clause. | ✓ |
| RF02 | [references.qualification](#referencesqualification) | References should be qualified if select has more than one referenced table/view. |  |
| RF03 | [references.consistent](#referencesconsistent) | Column references should be qualified consistently in single table statements. |  |
| RF04 | [references.keywords](#referenceskeywords) | Keywords should not be used as identifiers. |  |
| RF05 | [references.special_chars](#referencesspecial_chars) | Do not use special characters in identifiers. |  |
| RF06 | [references.quoting](#referencesquoting) | Unnecessary quoted identifier. |  |
| RF07 | [references.window_alias](#referenceswindow_alias) | Do not reference a column alias inside its own OVER clause. |  |
| ST01 | [structure.else_null](#structureelse_null) | Do not specify 'else null' in a case when statement (redundant). |  |
| ST02 | [structure.simple_case](#structuresimple_case) | Unnecessary 'CASE' statement. |  |
| ST03 | [structure.unused_cte](#structureunused_cte) | Query defines a CTE (common-table expression) but does not use it. | ✓ |
| ST04 | [structure.nested_case](#structurenested_case) | Nested ``CASE`` statement in ``ELSE`` clause could be flattened. |  |
| ST05 | [structure.subquery](#structuresubquery) | Join/From clauses should not contain subqueries. Use CTEs instead. |  |
| ST06 | [structure.column_order](#structurecolumn_order) | Select wildcards then simple targets before calculations and aggregates. |  |
| ST07 | [structure.using](#structureusing) | Prefer specifying join keys instead of using ``USING``. |  |
| ST08 | [structure.distinct](#structuredistinct) | Looking for DISTINCT before a bracket | ✓ |
| ST09 | [structure.join_condition_order](#structurejoin_condition_order) | Joins should list the table referenced earlier/later first. |  |
| ST10 | [structure.constant_expression](#structureconstant_expression) | Redundant constant expression. |  |
| ST11 | [structure.unused_join](#structureunused_join) | Joined table not referenced in query. |  |
| ST12 | [structure.consecutive_semicolons](#structureconsecutive_semicolons) | Remove consecutive semicolons. |  |
| TQ02 | [tsql.procedure_begin_end](#tsqlprocedure_begin_end) | Procedure body with multiple statements should be wrapped in BEGIN/END block. |  |
| TQ03 | [tsql.empty_batch](#tsqlempty_batch) | Remove empty batches. |  |
| TQ04 | [tsql.prefer_as_alias](#tsqlprefer_as_alias) | Use ANSI-style `AS` aliasing instead of `alias = expression`. |  |

## Rule Details

### aliasing.table

Implicit/explicit aliasing of table.

**Code:** `AL01`

**Groups:** `all`, `aliasing`

**Fixable:** Yes

**Anti-pattern**

In this example, the alias `voo` is implicit.

```sql
SELECT
    voo.a
FROM foo voo
```

**Best practice**

Add `AS` to make the alias explicit.

```sql
SELECT
    voo.a
FROM foo AS voo
```


### aliasing.column

Implicit/explicit aliasing of columns.

**Code:** `AL02`

**Groups:** `all`, `core`, `aliasing`

**Fixable:** Yes

**Anti-pattern**

In this example, the alias for column `a` is implicit.

```sql
SELECT
  a alias_col
FROM foo
```

**Best practice**

Add the `AS` keyword to make the alias explicit.

```sql
SELECT
    a AS alias_col
FROM foo
```


### aliasing.expression

Column expression without alias. Use explicit `AS` clause.

**Code:** `AL03`

**Groups:** `all`, `core`, `aliasing`

**Fixable:** No

**Anti-pattern**

In this example, there is no alias for both sums.

```sql
SELECT
    sum(a),
    sum(b)
FROM foo
```

**Best practice**

Add aliases.

```sql
SELECT
    sum(a) AS a_sum,
    sum(b) AS b_sum
FROM foo
```


### aliasing.unique.table

Table aliases should be unique within each clause.

**Code:** `AL04`

**Groups:** `all`, `core`, `aliasing`

**Fixable:** No

**Anti-pattern**

In this example, the alias t is reused for two different tables:

```sql
SELECT
    t.a,
    t.b
FROM foo AS t, bar AS t

-- This can also happen when using schemas where the
-- implicit alias is the table name:

SELECT
    a,
    b
FROM
    2020.foo,
    2021.foo
```

**Best practice**

Make all tables have a unique alias.

```sql
SELECT
    f.a,
    b.b
FROM foo AS f, bar AS b

-- Also use explicit aliases when referencing two tables
-- with the same name from two different schemas.

SELECT
    f1.a,
    f2.b
FROM
    2020.foo AS f1,
    2021.foo AS f2
```


### aliasing.unused

Tables should not be aliased if that alias is not used.

**Code:** `AL05`

**Groups:** `all`, `core`, `aliasing`

**Fixable:** Yes

**Anti-pattern**

In this example, alias `zoo` is not used.

```sql
SELECT
    a
FROM foo AS zoo
```

**Best practice**

Use the alias or remove it. An unused alias makes code harder to read without changing any functionality.

```sql
SELECT
    zoo.a
FROM foo AS zoo

-- Alternatively...

SELECT
    a
FROM foo
```


### aliasing.length

Identify aliases in from clause and join conditions

**Code:** `AL06`

**Groups:** `all`, `core`, `aliasing`

**Fixable:** No

**Anti-pattern**

In this example, alias `o` is used for the orders table.

```sql
SELECT
    SUM(o.amount) as order_amount,
FROM orders as o
```

**Best practice**

Avoid aliases. Avoid short aliases when aliases are necessary.

See also: [AL07](#aliasingforbid).

```sql
SELECT
    SUM(orders.amount) as order_amount,
FROM orders

SELECT
    replacement_orders.amount,
    previous_orders.amount
FROM
    orders AS replacement_orders
JOIN
    orders AS previous_orders
    ON replacement_orders.id = previous_orders.replacement_id
```


### aliasing.forbid

Avoid table aliases in from clauses and join conditions.

**Code:** `AL07`

**Groups:** `all`, `aliasing`

**Fixable:** Yes

This rule is intentionally strict, and avoiding aliases is not realistic or
desirable for many larger databases. For most users, [AL06](#aliasinglength) is
likely a more appropriate rule for encouraging understandable aliases.

**Anti-pattern**

In this example, alias o is used for the orders table, and c is used for customers table.

```sql
SELECT
    COUNT(o.customer_id) as order_amount,
    c.name
FROM orders as o
JOIN customers as c on o.id = c.user_id
```

**Best practice**

Avoid aliases.

```sql
SELECT
    COUNT(orders.customer_id) as order_amount,
    customers.name
FROM orders
JOIN customers on orders.id = customers.user_id

-- Self-join will not raise issue

SELECT
    table1.a,
    table_alias.b,
FROM
    table1
    LEFT JOIN table1 AS table_alias ON
        table1.foreign_key = table_alias.foreign_key
```


### aliasing.unique.column

Column aliases should be unique within each clause.

**Code:** `AL08`

**Groups:** `all`, `core`, `aliasing`

**Fixable:** No

**Anti-pattern**

In this example, alias o is used for the orders table, and c is used for customers table.

```sql
SELECT
    COUNT(o.customer_id) as order_amount,
    c.name
FROM orders as o
JOIN customers as c on o.id = c.user_id
```

**Best practice**

Avoid aliases.

```sql
SELECT
    COUNT(orders.customer_id) as order_amount,
    customers.name
FROM orders
JOIN customers on orders.id = customers.user_id

-- Self-join will not raise issue

SELECT
    table1.a,
    table_alias.b,
FROM
    table1
    LEFT JOIN table1 AS table_alias ON
        table1.foreign_key = table_alias.foreign_key
```


### aliasing.self_alias.column

Find self-aliased columns and fix them

**Code:** `AL09`

**Groups:** `all`, `core`, `aliasing`

**Fixable:** Yes

Column aliases should not alias to themselves.

Renaming a column to itself is redundant. This rule only removes aliases that
are exact copies of the column reference, including their quoting and casing.
Aliases that change the effective casing of an identifier are allowed.

**Anti-pattern**

Aliasing a column to itself where the alias is not needed to change its case.

```sql
SELECT
    col AS col,
    "Col" AS "Col",
    COL AS col
FROM table;
```

**Best practice**

Remove aliases that exactly repeat their column reference. Case-changing
aliases remain valid.

```sql
SELECT
    col,
    "Col",
    COL
FROM table;

SELECT
    col AS "Col",
    "col" AS "COL"
FROM table;
```


### aliasing.required

Derived tables must have an alias.

**Code:** `AL10`

**Groups:** `all`, `core`, `aliasing`

**Fixable:** No

A derived table (subquery in a `FROM` clause) without an alias will cause a
syntax error in most SQL dialects including MySQL, PostgreSQL, and T-SQL.

**Anti-pattern**

A subquery in a `FROM` clause without an alias.

```sql
SELECT *
FROM (
    SELECT 1 AS a
)
```

**Best practice**

Add an alias to the derived table.

```sql
SELECT *
FROM (
    SELECT 1 AS a
) AS derived
```


### ambiguous.distinct

Ambiguous use of 'DISTINCT' in a 'SELECT' statement with 'GROUP BY'.

**Code:** `AM01`

**Groups:** `all`, `core`, `ambiguous`

**Fixable:** No

**Anti-pattern**

`DISTINCT` and `GROUP BY` are conflicting.

```sql
SELECT DISTINCT
    a
FROM foo
GROUP BY a
```

**Best practice**

Remove `DISTINCT` or `GROUP BY`. In our case, removing `GROUP BY` is better.


```sql
SELECT DISTINCT
    a
FROM foo
```


### ambiguous.union

Look for UNION keyword not immediately followed by DISTINCT or ALL

**Code:** `AM02`

**Groups:** `all`, `core`, `ambiguous`

**Fixable:** Yes

**Anti-pattern**

In this example, `UNION DISTINCT` should be preferred over `UNION`, because explicit is better than implicit.


```sql
SELECT a, b FROM table_1
UNION
SELECT a, b FROM table_2
```

**Best practice**

Specify `DISTINCT` or `ALL` after `UNION` (note that `DISTINCT` is the default behavior).

```sql
SELECT a, b FROM table_1
UNION DISTINCT
SELECT a, b FROM table_2
```

**Dialects where this rule is skipped:** `duckdb`, `exasol`, `oracle`, `postgres`, `sparksql`, `sqlite`, `teradata`, `tsql`

### ambiguous.order_by

Ambiguous ordering directions for columns in order by clause.

**Code:** `AM03`

**Groups:** `all`, `ambiguous`

**Fixable:** Yes

**Anti-pattern**

In this example, the `ORDER BY` clause is ambiguous because some columns are explicitly ordered, while others are not.

```sql
SELECT
    a, b
FROM foo
ORDER BY a, b DESC
```

**Best practice**

If any columns in the `ORDER BY` clause specify `ASC` or `DESC`, they should all do so.

```sql
SELECT
    a, b
FROM foo
ORDER BY a ASC, b DESC
```


### ambiguous.column_count

Outermost query should produce known number of columns.

**Code:** `AM04`

**Groups:** `all`, `ambiguous`

**Fixable:** No

**Anti-pattern**

Querying all columns using `*` produces a query result where the number or ordering of columns changes if the upstream table's schema changes. This should generally be avoided because it can cause slow performance, cause important schema changes to go undetected, or break production code. For example:

* If a query does `SELECT t.*` and is expected to return columns `a`, `b`, and `c`, the actual columns returned will be wrong/different if columns are added to or deleted from the input table.
* `UNION` and `DIFFERENCE` clauses require the inputs have the same number of columns (and compatible types).
* `JOIN` queries may break due to new column name conflicts, e.g. the query references a column `c` which initially existed in only one input table but a column of the same name is added to another table.
* `CREATE TABLE (<<column schema>>) AS SELECT *`

```sql
WITH cte AS (
    SELECT * FROM foo
)

SELECT * FROM cte
UNION
SELECT a, b FROM t
```

**Best practice**

Somewhere along the "path" to the source data, specify columns explicitly.

```sql
WITH cte AS (
    SELECT * FROM foo
)

SELECT a, b FROM cte
UNION
SELECT a, b FROM t
```

### ambiguous.join

Join clauses should be fully qualified.

**Code:** `AM05`

**Groups:** `all`, `ambiguous`

**Fixable:** Yes

By default this rule is configured to enforce fully qualified `INNER JOIN` clauses, but not `[LEFT/RIGHT/FULL] OUTER JOIN`. If you prefer a stricter lint then this is configurable.

* `fully_qualify_join_types`: Which types of JOIN clauses should be fully qualified? Must be one of `['inner', 'outer', 'both']`.

**Anti-pattern**

A join is used without specifying the kind of join.

```sql
SELECT
    foo
FROM bar
JOIN baz;
```

**Best practice**

Use `INNER JOIN` rather than `JOIN`.

```sql
SELECT
    foo
FROM bar
INNER JOIN baz;
```


### ambiguous.column_references

Inconsistent column references in 'GROUP BY/ORDER BY' clauses.

**Code:** `AM06`

**Groups:** `all`, `core`, `ambiguous`

**Fixable:** No

**Anti-pattern**

In this example, the ORRDER BY clause mixes explicit and implicit order by column references.

```sql
SELECT
    a, b
FROM foo
ORDER BY a, b DESC
```

**Best practice**

If any columns in the ORDER BY clause specify ASC or DESC, they should all do so.

```sql
SELECT
    a, b
FROM foo
ORDER BY a ASC, b DESC
```


### ambiguous.set_columns

All queries in set expression should return the same number of columns.

**Code:** `AM07`

**Groups:** `all`, `ambiguous`

**Fixable:** No

**Anti-pattern**

When writing set expressions, all queries must return the same number of columns.

```sql
WITH cte AS (
    SELECT
        a,
        b
    FROM foo
)
SELECT * FROM cte
UNION
SELECT
    c,
    d,
    e
 FROM t
```

**Best practice**

Always specify columns when writing set queries and ensure that they all select same number of columns.

```sql
WITH cte AS (
    SELECT a, b FROM foo
)
SELECT
    a,
    b
FROM cte
UNION
SELECT
    c,
    d
FROM t
```


### ambiguous.join_condition

Implicit cross join detected.

**Code:** `AM08`

**Groups:** `all`, `ambiguous`

**Fixable:** Yes

**Anti-pattern**

Cross joins are valid, but rare in the wild - and more often created by mistake than on purpose. This rule catches situations where a cross join has been specified, but not explicitly and so the risk of a mistaken cross join is highly likely.

```sql
SELECT
    foo
FROM bar
JOIN baz;
```

**Best practice**

Use `CROSS JOIN`.

```sql
SELECT
    foo
FROM bar
CROSS JOIN baz;
```


### ambiguous.order_by_limit

LIMIT/OFFSET without ORDER BY.

**Code:** `AM09`

**Groups:** `all`, `ambiguous`

**Fixable:** No

**Anti-pattern**

Using `LIMIT` or `OFFSET` without `ORDER BY` leads to non-deterministic results, as the database may return different rows on successive executions.

```sql
SELECT *
FROM foo
LIMIT 10;
```

**Best practice**

Always use `ORDER BY` when using `LIMIT` or `OFFSET`.

```sql
SELECT *
FROM foo
ORDER BY id
LIMIT 10;
```

`OFFSET 0` without `LIMIT`, `FETCH` or `TOP` is allowed: it skips no rows, so the result does not depend on row order. Only a literal `0` written in the source is allowed; a templated value is still reported even when it renders as `0`. It is also still reported when the file has a parse error, because the unparsable part may hide a `LIMIT` or `FETCH`.


### capitalisation.keywords

Inconsistent capitalisation of keywords.

**Code:** `CP01`

**Groups:** `all`, `core`, `capitalisation`

**Fixable:** Yes

**Anti-pattern**

In this example, select is in lower-case whereas `FROM` is in upper-case.

```sql
select
    a
FROM foo
```

**Best practice**

Make all keywords either in upper-case or in lower-case.

```sql
SELECT
    a
FROM foo

-- Also good

select
    a
from foo
```


### capitalisation.identifiers

Inconsistent capitalisation of unquoted identifiers.

**Code:** `CP02`

**Groups:** `all`, `core`, `capitalisation`

**Fixable:** Yes

This rule applies to all unquoted identifiers, whether references or aliases, and
whether they refer to columns or other objects such as tables or schemas.

**Note:** In most dialects, unquoted identifiers are treated as case-insensitive,
so the fixes proposed by this rule do not change the interpretation of the query.
However, some databases—notably BigQuery, Trino, and ClickHouse—use the casing
of unquoted identifiers when determining the casing of column headings in results.

Because this behavior is limited to a few dialects and is not widely understood,
it is considered an antipattern. If identifier case matters, quote the identifier.
If you or your organization intentionally rely on this behavior, disable this rule.

**Anti-pattern**

In this example, unquoted identifier `a` is in lower-case but `B` is in upper-case.

```sql
select
    a,
    B
from foo
```

In this more complicated example, references and aliases for columns and tables
use mixed capitalization. That inconsistency is acceptable for quoted identifiers,
but not for unquoted identifiers.

```sql
select
    col_1 + Col_2 as COL_3,
    "COL_4" as Col_5
from Foo as BAR
```

**Best practice**

Ensure all unquoted identifiers are either in upper-case or in lower-case.

```sql
select
    a,
    b
from foo;

-- ...also good...

select
    A,
    B
from foo;

-- ...or for comparison with our more complex example, this too:

select
    col_1 + col_2 as col_3,
    "COL_4" as col_5
from foo as bar
```


### capitalisation.functions

Inconsistent capitalisation of function names.

**Code:** `CP03`

**Groups:** `all`, `core`, `capitalisation`

**Fixable:** Yes

**Anti-pattern**

In this example, the two `SUM` functions don’t have the same capitalisation.

```sql
SELECT
    sum(a) AS aa,
    SUM(b) AS bb
FROM foo
```

**Best practice**

Make the case consistent.


```sql
SELECT
    sum(a) AS aa,
    sum(b) AS bb
FROM foo
```


### capitalisation.literals

Inconsistent capitalisation of boolean/null literal.

**Code:** `CP04`

**Groups:** `all`, `core`, `capitalisation`

**Fixable:** Yes

**Anti-pattern**

In this example, `null` and `false` are in lower-case whereas `TRUE` is in upper-case.

```sql
select
    a,
    null,
    TRUE,
    false
from foo
```

**Best practice**

Ensure all literal `null`/`true`/`false` literals are consistently upper or lower case

```sql
select
    a,
    NULL,
    TRUE,
    FALSE
from foo

-- Also good

select
    a,
    null,
    true,
    false
from foo
```


### capitalisation.types

Inconsistent capitalisation of datatypes.

**Code:** `CP05`

**Groups:** `all`, `core`, `capitalisation`

**Fixable:** Yes

This rule is disabled for ClickHouse because its data type names are case-sensitive.

**Anti-pattern**

In this example, `int` and `unsigned` are in lower-case whereas `VARCHAR` is in upper-case.

```sql
CREATE TABLE t (
    a int unsigned,
    b VARCHAR(15)
);
```

**Best practice**

Ensure all datatypes are consistently upper or lower case

```sql
CREATE TABLE t (
    a INT UNSIGNED,
    b VARCHAR(15)
);
```


### convention.not_equal

Consistent usage of ``!=`` or ``<>`` for "not equal to" operator.

**Code:** `CV01`

**Groups:** `all`, `convention`

**Fixable:** Yes

**Anti-pattern**

Consistent usage of `!=` or `<>` for "not equal to" operator.

```sql
SELECT * FROM X WHERE 1 <> 2 AND 3 != 4;
```

**Best practice**

Ensure all "not equal to" comparisons are consistent, not mixing `!=` and `<>`.

```sql
SELECT * FROM X WHERE 1 != 2 AND 3 != 4;
```

**Dialects where this rule is skipped:** `teradata`

### convention.coalesce

Use 'COALESCE' instead of 'IFNULL' or 'NVL'.

**Code:** `CV02`

**Groups:** `all`, `convention`

**Fixable:** Yes

**Anti-pattern**

`IFNULL` or `NVL` are used to fill `NULL` values.

```sql
SELECT ifnull(foo, 0) AS bar,
FROM baz;

SELECT nvl(foo, 0) AS bar,
FROM baz;
```

**Best practice**

Use COALESCE instead. COALESCE is universally supported, whereas Redshift doesn’t support IFNULL and BigQuery doesn’t support NVL. Additionally, COALESCE is more flexible and accepts an arbitrary number of arguments.

```sql
SELECT coalesce(foo, 0) AS bar,
FROM baz;
```


### convention.select_trailing_comma

Trailing commas within select clause

**Code:** `CV03`

**Groups:** `all`, `core`, `convention`

**Fixable:** Yes

Set `select_clause_trailing_comma` to `require_multiline_forbid_single_line`
to require trailing commas only for multiline SELECT clauses. This uses the
rendered SQL from the SELECT keyword through the last target, ignoring trailing
comments, whitespace and commas when determining whether a clause is multiline.

**Anti-pattern**

In this example, the last selected column has a trailing comma.

```sql
SELECT
    a,
    b,
FROM foo
```

**Best practice**

Remove the trailing comma.

```sql
SELECT
    a,
    b
FROM foo
```


### convention.count_rows

Use consistent syntax to express "count number of rows".

**Code:** `CV04`

**Groups:** `all`, `core`, `convention`

**Fixable:** Yes

**Anti-pattern**

In this example, `count(1)` is used to count the number of rows in a table.

```sql
select
    count(1)
from table_a
```

**Best practice**

Use count(*) unless specified otherwise by config prefer_count_1, or prefer_count_0 as preferred.

```sql
select
    count(*)
from table_a
```


### convention.is_null

Relational operators should not be used to check for NULL values.

**Code:** `CV05`

**Groups:** `all`, `core`, `convention`

**Fixable:** Yes

**Anti-pattern**

In this example, the `=` operator is used to check for `NULL` values.

```sql
SELECT
    a
FROM foo
WHERE a = NULL
```

**Best practice**

Use `IS` or `IS NOT` to check for `NULL` values.

```sql
SELECT
    a
FROM foo
WHERE a IS NULL
```


### convention.terminator

Statements must end with a semi-colon.

**Code:** `CV06`

**Groups:** `all`, `convention`

**Fixable:** Yes

**Anti-pattern**

A statement is not immediately terminated with a semi-colon. The `•` represents space.

```sql
SELECT
    a
FROM foo

;

SELECT
    b
FROM bar••;
```

**Best practice**

Immediately terminate the statement with a semi-colon.

```sql
SELECT
    a
FROM foo;
```

### convention.statement_brackets

Top-level statements should not be wrapped in brackets.

**Code:** `CV07`

**Groups:** `all`, `convention`

**Fixable:** Yes

**Anti-pattern**

A top-level statement is wrapped in brackets.

```sql
 (SELECT
     foo
 FROM bar)

 -- This also applies to statements containing a sub-query.

 (SELECT
     foo
 FROM (SELECT * FROM bar))
```

**Best practice**

Don’t wrap top-level statements in brackets.

```sql
 SELECT
     foo
 FROM bar

 -- Likewise for statements containing a sub-query.

 SELECT
     foo
 FROM (SELECT * FROM bar)
```


### convention.left_join

Use LEFT JOIN instead of RIGHT JOIN.

**Code:** `CV08`

**Groups:** `all`, `convention`

**Fixable:** No

**Anti-pattern**

`RIGHT JOIN` is used.

```sql
SELECT
    foo.col1,
    bar.col2
FROM foo
RIGHT JOIN bar
    ON foo.bar_id = bar.id;
```

**Best practice**

Refactor and use ``LEFT JOIN`` instead.

```sql
SELECT
    foo.col1,
    bar.col2
FROM bar
LEFT JOIN foo
   ON foo.bar_id = bar.id;
```


### convention.blocked_words

Block a list of configurable words from being used.

**Code:** `CV09`

**Groups:** `all`, `convention`

**Fixable:** No

This generic rule can be useful to prevent certain keywords, functions, or objects
from being used. Only whole words can be blocked, not phrases, nor parts of words.

This block list is case insensitive.

**Example use cases**

* We prefer ``BOOL`` over ``BOOLEAN`` and there is no existing rule to enforce
  this. Until such a rule is written, we can add ``BOOLEAN`` to the deny list
  to cause a linting error to flag this.
* We have deprecated a schema/table/function and want to prevent it being used
  in future. We can add that to the denylist and then add a ``-- noqa: CV09`` for
  the few exceptions that still need to be in the code base for now.

**Anti-pattern**

If the ``blocked_words`` config is set to ``deprecated_table,bool`` then the following will flag:

```sql
SELECT * FROM deprecated_table WHERE 1 = 1;
CREATE TABLE myschema.t1 (a BOOL);
```

**Best practice**

Do not used any blocked words.

```sql
SELECT * FROM my_table WHERE 1 = 1;
CREATE TABLE myschema.t1 (a BOOL);
```


### convention.quoted_literals

Consistent usage of preferred quotes for quoted literals.

**Code:** `CV10`

**Groups:** `all`, `convention`

**Fixable:** Yes

**Anti-pattern**

```sql
select
    "abc",
    'abc',
    "\"",
    "abc" = 'abc'
from foo
```

**Best practice**

Ensure all quoted literals use preferred quotes, unless escaping can be reduced by using alternate quotes.

```sql
select
    "abc",
    "abc",
    '"',
    "abc" = "abc"
from foo
```P        


### convention.casting_style

Enforce consistent type casting style.

**Code:** `CV11`

**Groups:** `all`, `convention`

**Fixable:** Yes

**Anti-pattern**

Using a mixture of `CONVERT`, `::`, and `CAST` when `preferred_type_casting_style` config is set to `consistent` (default).

```sql
SELECT
    CONVERT(int, 1) AS bar,
    100::int::text,
    CAST(10 AS text) AS coo
FROM foo;
```

**Best Practice**

Use a consistent type casting style.

```sql
SELECT
    CAST(1 AS int) AS bar,
    CAST(CAST(100 AS int) AS text),
    CAST(10 AS text) AS coo
FROM foo;
```

MySQL, MariaDB, Doris, and StarRocks use `CONVERT(expr, type)`, while T-SQL
uses `CONVERT(type, expr)`. Rewrites preserve each dialect's argument order.
`CONVERT(expr USING charset)` performs character set transcoding and is left unchanged.

**Dialects where this rule is skipped:** `athena`, `teradata`, `trino`

### convention.join_condition

Join conditions should use the JOIN ... ON syntax.

**Code:** `CV12`

**Groups:** `all`, `convention`

**Fixable:** Yes

**Anti-pattern**

Placing join conditions in the `WHERE` clause instead of using `JOIN ... ON` mixes join logic with filtering logic, making queries harder to read.

```sql
SELECT
    foo
FROM bar
JOIN baz
WHERE bar.id = baz.id;
```

**Best practice**

Use `JOIN ... ON` to specify join conditions.

```sql
SELECT
    foo
FROM bar
JOIN baz ON bar.id = baz.id;
```


### convention.last_select_star

The final SELECT of a CTE model should be `SELECT * FROM ...`.

**Code:** `CV13`

**Groups:** `all`, `convention`

**Fixable:** No

This is a convention popularised by the dbt
[style guide](https://docs.getdbt.com/best-practices/how-we-style/0-how-we-style-our-dbt-projects),
where the final statement of a model is a "passthrough" select from the last
CTE. Keeping the final select as `SELECT * FROM final` makes a model easier to
debug, because the source of the final result set can be swapped by changing a
single line (for example replacing `final` with an earlier CTE).

To avoid flagging ad-hoc queries, this rule only applies when the *last*
top-level statement of a file is a `WITH ... SELECT` (i.e. it uses CTEs). Plain
`SELECT` statements, and files ending in DML or DDL, are not in scope. The final
select must also be a pure passthrough: a lone `SELECT * FROM <cte>` with no
further transformation (`WHERE`, `GROUP BY`, `DISTINCT`, `ORDER BY`, `LIMIT`,
etc.).

This convention is opinionated and not universally agreed upon, so this rule is
**disabled by default**. It can be enabled with the `force_enable = True` flag:

```cfg
[sqruff:rules:convention.last_select_star]
force_enable = True
```

**Anti-pattern**

The final select of a CTE model lists explicit columns rather than selecting
everything from the final CTE.

```sql
WITH final AS (
    SELECT
        a,
        b
    FROM foo
)

SELECT
    a,
    b
FROM final
```

**Best practice**

Select everything from the final CTE.

```sql
WITH final AS (
    SELECT
        a,
        b
    FROM foo
)

SELECT * FROM final
```


### jinja.padding

Jinja tags should have a single whitespace on either side.

**Code:** `JJ01`

**Groups:** `all`, `core`, `jinja`

**Fixable:** Yes

This rule is only active if the `jinja` templater (or one of its subclasses,
like the `dbt` templater) is used for the current file.

**Anti-pattern**

Jinja tags with either no whitespace or very long whitespace are hard to read.

```jinja
SELECT {{a}} from {{ref('foo')}}
```

**Best practice**

A single whitespace surrounding Jinja tags, alternatively longer gaps containing
newlines are acceptable.

```jinja
SELECT {{ a }} from {{ ref('foo') }};
```


### layout.spacing

Inappropriate Spacing.

**Code:** `LT01`

**Groups:** `all`, `core`, `layout`

**Fixable:** Yes

**Anti-pattern**

In this example, spacing is all over the place and is represented by `•`.

```sql
SELECT
    a,        b(c) as d••
FROM foo••••
JOIN bar USING(a)
```

**Best practice**

- Unless an indent or preceding a comment, whitespace should be a single space.
- There should also be no trailing whitespace at the ends of lines.
- There should be a space after USING so that it’s not confused for a function.

```sql
SELECT
    a, b(c) as d
FROM foo
JOIN bar USING (a)
```


### layout.indent

Incorrect Indentation.

**Code:** `LT02`

**Groups:** `all`, `core`, `layout`

**Fixable:** Yes

**Anti-pattern**

The ``•`` character represents a space and the ``→`` character represents a tab.
In this example, the third line contains five spaces instead of four and
the second line contains two spaces and one tab.

```sql
SELECT
••→a,
•••••b
FROM foo
```

**Best practice**

Change the indentation to use a multiple of four spaces. This example also assumes that the indent_unit config value is set to space. If it had instead been set to tab, then the indents would be tabs instead.

```sql
SELECT
••••a,
••••b
FROM foo
```


### layout.operators

Operators should follow a standard for being before/after newlines.

**Code:** `LT03`

**Groups:** `all`, `layout`

**Fixable:** Yes

The configuration for whether operators should be `trailing` or `leading` is part of layout configuration. The default configuration is:

```cfg
[sqlfluff:layout:type:binary_operator]
line_position = leading

[sqlfluff:layout:type:comparison_operator]
line_position = leading

[sqlfluff:layout:type:assignment_operator]
line_position = leading
```

Use `leading:attached` or `trailing:attached` to require an operator to share
a line with the following or preceding token, respectively. Without
`:attached`, an operator on its own line is allowed.

**Anti-pattern**

In this example, if line_position = leading (or unspecified, as is the default), then the operator + should not be at the end of the second line.

```sql
SELECT
    a +
    b
FROM foo
```

**Best practice**

If line_position = leading (or unspecified, as this is the default), place the operator after the newline.

```sql
SELECT
    a
    + b
FROM foo
```

If line_position = trailing, place the operator before the newline.

```sql
SELECT
    a +
    b
FROM foo
```


### layout.commas

Leading/Trailing comma enforcement.

**Code:** `LT04`

**Groups:** `all`, `layout`

**Fixable:** Yes

The configuration for whether operators should be `trailing` or `leading` is part of layout configuration. The default configuration is:

```cfg
[sqlfluff:layout:type:comma]
line_position = trailing
```

**Anti-pattern**

There is a mixture of leading and trailing commas.

```sql
SELECT
    a
    , b,
    c
FROM foo
```

**Best practice**

By default, sqruff prefers trailing commas. However it is configurable for leading commas. The chosen style must be used consistently throughout your SQL.

```sql
SELECT
    a,
    b,
    c
FROM foo

-- Alternatively, set the configuration file to 'leading'
-- and then the following would be acceptable:

SELECT
    a
    , b
    , c
FROM foo
```


### layout.long_lines

Line is too long.

**Code:** `LT05`

**Groups:** `all`, `core`, `layout`

**Fixable:** Yes

**Anti-pattern**

In this example, the line is too long.

```sql
SELECT
    my_function(col1 + col2, arg2, arg3) over (partition by col3, col4 order by col5 rows between unbounded preceding and current row) as my_relatively_long_alias,
    my_other_function(col6, col7 + col8, arg4) as my_other_relatively_long_alias,
    my_expression_function(col6, col7 + col8, arg4) = col9 + col10 as another_relatively_long_alias
FROM my_table
```

**Best practice**

Wraps the line to be within the maximum line length.

```sql
SELECT
    my_function(col1 + col2, arg2, arg3)
        over (
            partition by col3, col4
            order by col5 rows between unbounded preceding and current row
        )
        as my_relatively_long_alias,
    my_other_function(col6, col7 + col8, arg4)
        as my_other_relatively_long_alias,
    my_expression_function(col6, col7 + col8, arg4)
    = col9 + col10 as another_relatively_long_alias
FROM my_table
```

### layout.functions

Function name not immediately followed by parenthesis.

**Code:** `LT06`

**Groups:** `all`, `core`, `layout`

**Fixable:** Yes

**Anti-pattern**

In this example, there is a space between the function and the parenthesis.

```sql
SELECT
    sum (a)
FROM foo
```

**Best practice**

Remove the space between the function and the parenthesis.

```sql
SELECT
    sum(a)
FROM foo
```


### layout.cte_bracket

'WITH' clause closing bracket should be on a new line.

**Code:** `LT07`

**Groups:** `all`, `core`, `layout`

**Fixable:** Yes

**Anti-pattern**

In this example, the closing bracket is on the same line as CTE.

```sql
 WITH zoo AS (
     SELECT a FROM foo)

 SELECT * FROM zoo
```

**Best practice**

Move the closing bracket on a new line.

```sql
WITH zoo AS (
    SELECT a FROM foo
)

SELECT * FROM zoo
```


### layout.cte_newline

Blank line expected but not found after CTE closing bracket.

**Code:** `LT08`

**Groups:** `all`, `core`, `layout`

**Fixable:** Yes

**Anti-pattern**

There is no blank line after the CTE closing bracket. In queries with many CTEs, this hinders readability.

```sql
WITH plop AS (
    SELECT * FROM foo
)
SELECT a FROM plop
```

**Best practice**

Add a blank line.

```sql
WITH plop AS (
    SELECT * FROM foo
)

SELECT a FROM plop
```


### layout.select_targets

Select targets should be on a new line unless there is only one select target.

**Code:** `LT09`

**Groups:** `all`, `layout`

**Fixable:** Yes

**Anti-pattern**

Multiple select targets on the same line.

By default (`single_target_policy = same_line`), a single select target is
allowed to remain on the same line as the `SELECT` keyword. Set
`single_target_policy = new_line` to require all select targets, including
single ones, to be placed on a new line.

```sql
select a, b
from foo;

-- Single select target on its own line
-- (with default `single_target_policy = same_line`).

SELECT
    a
FROM foo;
```

**Best practice**

Multiple select targets each on their own line.

```sql
select
    a,
    b
from foo;

-- Single select target on the same line as the `SELECT`
-- keyword (with default `single_target_policy = same_line`).

SELECT a
FROM foo;

-- With `single_target_policy = new_line`, single select
-- targets must also be on a new line for consistency.

SELECT
    a
FROM foo;

-- When select targets span multiple lines, however they
-- can still be on a new line.

SELECT
    SUM(
        1 + SUM(
            2 + 3
        )
    ) AS col
FROM test_table;
```


### layout.select_modifiers

'SELECT' modifiers (e.g. 'DISTINCT') must be on the same line as 'SELECT'.

**Code:** `LT10`

**Groups:** `all`, `core`, `layout`

**Fixable:** Yes

**Anti-pattern**

In this example, the `DISTINCT` modifier is on the next line after the `SELECT` keyword.

```sql
select
    distinct a,
    b
from x
```

**Best practice**

Move the `DISTINCT` modifier to the same line as the `SELECT` keyword.

```sql
select distinct
    a,
    b
from x
```


### layout.set_operators

Set operators should be surrounded by newlines.

**Code:** `LT11`

**Groups:** `all`, `core`, `layout`

**Fixable:** Yes

**Anti-pattern**

In this example, `UNION ALL` is not on a line itself.

```sql
SELECT 'a' AS col UNION ALL
SELECT 'b' AS col
```

**Best practice**

Place `UNION ALL` on its own line.

```sql
SELECT 'a' AS col
UNION ALL
SELECT 'b' AS col
```


### layout.end_of_file

Files must end with a single trailing newline.

**Code:** `LT12`

**Groups:** `all`, `core`, `layout`

**Fixable:** Yes

**Anti-pattern**

The content in file does not end with a single trailing newline. The $ represents end of file.

```sql
 SELECT
     a
 FROM foo$

 -- Ending on an indented line means there is no newline
 -- at the end of the file, the • represents space.

 SELECT
 ••••a
 FROM
 ••••foo
 ••••$

 -- Ending on a semi-colon means the last line is not a
 -- newline.

 SELECT
     a
 FROM foo
 ;$

 -- Ending with multiple newlines.

 SELECT
     a
 FROM foo

 $
```

**Best practice**

Add trailing newline to the end. The $ character represents end of file.

```sql
 SELECT
     a
 FROM foo
 $

 -- Ensuring the last line is not indented so is just a
 -- newline.

 SELECT
 ••••a
 FROM
 ••••foo
 $

 -- Even when ending on a semi-colon, ensure there is a
 -- newline after.

 SELECT
     a
 FROM foo
 ;
 $
```


### layout.start_of_file

Files must not begin with newlines or whitespace.

**Code:** `LT13`

**Groups:** `all`, `layout`

**Fixable:** Yes

**Anti-pattern**

The file begins with newlines or whitespace. The ^ represents the beginning of the file.

```sql
 ^

 SELECT
     a
 FROM foo

 -- Beginning on an indented line is also forbidden,
 -- (the • represents space).

 ••••SELECT
 ••••a
 FROM
 ••••foo
```

**Best practice**

Start file on either code or comment. (The ^ represents the beginning of the file.)

```sql
 ^SELECT
     a
 FROM foo

 -- Including an initial block comment.

 ^/*
 This is a description of my SQL code.
 */
 SELECT
     a
 FROM
     foo

 -- Including an initial inline comment.

 ^--This is a description of my SQL code.
 SELECT
     a
 FROM
     foo
```


### layout.keyword_newline

Keyword clause newline enforcement.

**Code:** `LT14`

**Groups:** `all`, `layout`

**Fixable:** Yes

This rule checks the following clause types:

- `SELECT`
- `FROM`
- `WHERE`
- `JOIN`
- `GROUP BY`
- `ORDER BY`
- `HAVING`
- `LIMIT`

**Anti-pattern**

In this example, some clauses share a line while others don't,
creating inconsistent formatting.

```sql
SELECT a
FROM foo WHERE a = 1
```

**Best practice**

Each clause should start on a new line.

```sql
SELECT a
FROM foo
WHERE a = 1
```


### layout.newlines

Too many consecutive blank lines.

**Code:** `LT15`

**Groups:** `all`, `layout`

**Fixable:** Yes
**Anti-pattern**

In this example, the maximum number of empty lines inside a statement is set to 0.

```sql
SELECT 'a' AS col
FROM tab


WHERE x = 4
ORDER BY y


LIMIT 5
;
```

**Best practice**

```sql
SELECT 'a' AS col
FROM tab
WHERE x = 4
ORDER BY y
LIMIT 5
;
```

A minimum can also be required between statements. With
`minimum_empty_lines_between_statements = 1`, this is an anti-pattern:

```sql
SELECT a FROM tab;
SELECT b FROM tab;
```

and this is the best practice:

```sql
SELECT a FROM tab;

SELECT b FROM tab;
```

The minimum defaults to `0`, which leaves the rule's existing behaviour
unchanged. It applies only between statements, never inside one or between
batches, matching the scope its name describes.

`minimum_empty_lines_between_statements` is capped by
`maximum_empty_lines_between_statements`. The two settings validate
independently, so a minimum above the maximum is accepted configuration, but no
file can satisfy both: the minimum inserts blank lines and the maximum deletes
them straight back, so `sqruff fix` alternates between the two results on every
run instead of converging. Where the cap changes what would otherwise be
reported, a warning is emitted naming both values.

### oracle.empty_batch

Remove empty batches.

**Code:** `OR01`

**Groups:** `all`, `oracle`

**Fixable:** Yes

**Anti-pattern**

Empty batches (containing only `/` statements) should be removed.

```sql
SELECT 1 FROM DUAL;

/

/
```

**Best practice**

Remove empty batches.

```sql
SELECT 1 FROM DUAL;

/
```


### postgres.excessive_locks

Avoid excessive locks in PostgreSQL DDL statements.

**Code:** `PG01`

**Groups:** `all`, `postgres`

**Fixable:** No

PostgreSQL DDL operations can block reads or writes for the duration of an operation.
This rule is disabled by default; set `force_enable = true` to enable it for
PostgreSQL.

**Anti-pattern**

```sql
CREATE INDEX idx_foo ON bar (tenant_id);
DROP INDEX idx_foo;
REINDEX INDEX idx_foo;
REFRESH MATERIALIZED VIEW my_view;
```

**Best practice**

```sql
CREATE INDEX CONCURRENTLY idx_foo ON bar (tenant_id);
DROP INDEX CONCURRENTLY idx_foo;
REINDEX INDEX CONCURRENTLY idx_foo;
REFRESH MATERIALIZED VIEW CONCURRENTLY my_view;
```


### postgres.not_valid_foreign_key

Create PostgreSQL foreign keys as NOT VALID before validating separately.

**Code:** `PG02`

**Groups:** `all`, `postgres`

**Fixable:** No

Adding a foreign key constraint normally validates existing rows during `ALTER TABLE`.
On large tables this can hold locks longer than necessary. This PostgreSQL-only
rule is disabled by default; set `force_enable = true` to enable it.

**Anti-pattern**

```sql
ALTER TABLE foo ADD CONSTRAINT fk_bar FOREIGN KEY (bar_id) REFERENCES bar (id);
```

**Best practice**

```sql
ALTER TABLE foo ADD CONSTRAINT fk_bar FOREIGN KEY (bar_id) REFERENCES bar (id) NOT VALID;
ALTER TABLE foo VALIDATE CONSTRAINT fk_bar;
```


### references.from

References cannot reference objects not present in 'FROM' clause.

**Code:** `RF01`

**Groups:** `all`, `core`, `references`

**Fixable:** No

For Trino, single-source SELECTs are exempt by default because dotted
references may access ROW fields. SELECTs with multiple sources are still
checked. Set `force_enable = True` to check single-source SELECTs strictly too.

**Anti-pattern**

In this example, the reference `vee` has not been declared.

```sql
SELECT
    vee.a
FROM foo
```

**Best practice**

Remove the reference.

```sql
SELECT
    a
FROM foo
```


### references.qualification

References should be qualified if select has more than one referenced table/view.

**Code:** `RF02`

**Groups:** `all`, `references`

**Fixable:** No

**Anti-pattern**

In this example, the reference `vee` has not been declared, and the variables `a` and `b` are potentially ambiguous.

```sql
SELECT a, b
FROM foo
LEFT JOIN vee ON vee.a = foo.a
```

**Best practice**

Add the references.

```sql
SELECT foo.a, vee.b
FROM foo
LEFT JOIN vee ON vee.a = foo.a
```


### references.consistent

Column references should be qualified consistently in single table statements.

**Code:** `RF03`

**Groups:** `all`, `references`

**Fixable:** Yes

**Anti-pattern**

In this example, only the reference to `b` is qualified.

```sql
SELECT
    a,
    foo.b
FROM foo
```

**Best practice**

Either all column references should be qualified, or all unqualified.

```sql
SELECT
    a,
    b
FROM foo

-- Also good

SELECT
    foo.a,
    foo.b
FROM foo
```

**Dialects where this rule is skipped:** `athena`, `bigquery`, `hive`, `redshift`

### references.keywords

Keywords should not be used as identifiers.

**Code:** `RF04`

**Groups:** `all`, `references`

**Fixable:** No

**Anti-pattern**

In this example, `SUM` (a built-in function) is used as an alias.

```sql
SELECT
    sum.a
FROM foo AS sum
```

**Best practice**

Avoid using keywords as the name of an alias.

```sql
SELECT
    vee.a
FROM foo AS vee
```


### references.special_chars

Do not use special characters in identifiers.

**Code:** `RF05`

**Groups:** `all`, `references`

**Fixable:** No

**Anti-pattern**

Using special characters within identifiers when creating or aliasing objects.

```sql
CREATE TABLE DBO.ColumnNames
(
    [Internal Space] INT,
    [Greater>Than] INT,
    [Less<Than] INT,
    Number# INT
)
```

**Best practice**

Identifiers should include only alphanumerics and underscores.

```sql
CREATE TABLE DBO.ColumnNames
(
    [Internal_Space] INT,
    [GreaterThan] INT,
    [LessThan] INT,
    NumberVal INT
)
```


### references.quoting

Unnecessary quoted identifier.

**Code:** `RF06`

**Groups:** `all`, `references`

**Fixable:** Yes

This rule checks whether quoted identifiers can be safely unquoted. By default,
quotes are removed only when the unquoted identifier resolves to the same case in
the selected dialect. Set `case_sensitive = False` to remove quotes regardless of
identifier case; identifiers containing spaces, special characters, or keywords
remain quoted.

Uppercase-folding dialects such as Snowflake, BigQuery, TSQL, and Oracle can safely
unquote identifiers such as `"FOO"`. Lowercase-folding dialects such as Athena,
Hive, and Postgres can safely unquote `"foo"`. Case-insensitive dialects such as
DuckDB and SparkSQL can safely unquote any otherwise-valid identifier.

**Anti-pattern**

In these examples, valid identifiers in each dialect's default case are needlessly
quoted.

```sql
SELECT "foo" as "bar";  -- Lowercase dialects such as Postgres
SELECT "FOO" as "BAR";  -- Uppercase dialects such as Snowflake
```

**Best practice**

Use unquoted identifiers where possible.

```sql
SELECT foo as bar;
SELECT FOO as BAR;

-- Case-sensitive identifiers and identifiers which cannot be unquoted retain
-- their quotes.
SELECT "Case_Sensitive_Identifier", "Identifier with spaces", "SELECT";
```

When `prefer_quoted_identifiers = True`, the quotes are always necessary, no matter if the identifier is valid, a reserved keyword, or contains special characters.

Automatic fixes are available when the dialect has a single context-independent
identifier quote style. Other dialects report the violation without a fix.

When `prefer_quoted_keywords = True`, SQLite keyword identifiers can also be
fixed automatically. Set `prefer_quoted_keyword_style` to `double_quotes` (the
default) or `backticks` to choose the inserted and normalized quote style. Other
dialects continue to report quoted-keyword violations without a fix.

**Anti-pattern**

In this example, a valid unquoted identifier, that is also not a reserved keyword, is required to be quoted.

```sql
SELECT 123 as foo
```

**Best practice**

Use quoted identifiers.

```sql
SELECT 123 as "foo" -- For ANSI, ...
-- or
SELECT 123 as `foo` -- For BigQuery, MySql, ...
```

### references.window_alias

Do not reference a column alias inside its own OVER clause.

**Code:** `RF07`

**Groups:** `all`, `references`

**Fixable:** No

Window functions are evaluated before SELECT-list aliases are applied. An
unqualified reference in PARTITION BY or ORDER BY which matches an alias may
instead resolve to a column from a joined table. This rule is disabled by
default; set `force_enable = true` to enable it.

**Anti-pattern**

```sql
SELECT t1.col1 AS id,
       ROW_NUMBER() OVER (PARTITION BY id ORDER BY t1.ts) AS rn
FROM t1 LEFT JOIN t2 ON t1.col1 = t2.id
```

**Best practice**

```sql
SELECT t1.col1 AS id,
       ROW_NUMBER() OVER (PARTITION BY t1.col1 ORDER BY t1.ts) AS rn
FROM t1 LEFT JOIN t2 ON t1.col1 = t2.id
```

### structure.else_null

Do not specify 'else null' in a case when statement (redundant).

**Code:** `ST01`

**Groups:** `all`, `structure`

**Fixable:** Yes

**Anti-pattern**

```sql
select
    case
        when name like '%cat%' then 'meow'
        when name like '%dog%' then 'woof'
        else null
    end
from x
```

**Best practice**

Omit `else null`

```sql
select
    case
        when name like '%cat%' then 'meow'
        when name like '%dog%' then 'woof'
    end
from x
```


### structure.simple_case

Unnecessary 'CASE' statement.

**Code:** `ST02`

**Groups:** `all`, `structure`

**Fixable:** Yes

**Anti-pattern**

CASE statement returns booleans.

```sql
select
    case
        when fab > 0 then true
        else false
    end as is_fab
from fancy_table

-- This rule can also simplify CASE statements
-- that aim to fill NULL values.

select
    case
        when fab is null then 0
        else fab
    end as fab_clean
from fancy_table

-- This also covers where the case statement
-- replaces NULL values with NULL values.

select
    case
        when fab is null then null
        else fab
    end as fab_clean
from fancy_table
```

**Best practice**

Reduce to WHEN condition within COALESCE function.

```sql
select
    coalesce(fab > 0, false) as is_fab
from fancy_table

-- To fill NULL values.

select
    coalesce(fab, 0) as fab_clean
from fancy_table

-- NULL filling NULL.

select fab as fab_clean
from fancy_table
```


### structure.unused_cte

Query defines a CTE (common-table expression) but does not use it.

**Code:** `ST03`

**Groups:** `all`, `core`, `structure`

**Fixable:** No

**Anti-pattern**

Defining a CTE that is not used by the query is harmless, but it means the code is unnecessary and could be removed.

```sql
WITH cte1 AS (
  SELECT a
  FROM t
),
cte2 AS (
  SELECT b
  FROM u
)

SELECT *
FROM cte1
```

**Best practice**

Remove unused CTEs.

```sql
WITH cte1 AS (
  SELECT a
  FROM t
)

SELECT *
FROM cte1
```


### structure.nested_case

Nested ``CASE`` statement in ``ELSE`` clause could be flattened.

**Code:** `ST04`

**Groups:** `all`, `structure`

**Fixable:** Yes

## Anti-pattern

In this example, the outer `CASE`'s `ELSE` is an unnecessary, nested `CASE`.

```sql
SELECT
  CASE
    WHEN species = 'Cat' THEN 'Meow'
    ELSE
    CASE
       WHEN species = 'Dog' THEN 'Woof'
    END
  END as sound
FROM mytable
```

## Best practice

Move the body of the inner `CASE` to the end of the outer one.

```sql
SELECT
  CASE
    WHEN species = 'Cat' THEN 'Meow'
    WHEN species = 'Dog' THEN 'Woof'
  END AS sound
FROM mytable
```


### structure.subquery

Join/From clauses should not contain subqueries. Use CTEs instead.

**Code:** `ST05`

**Groups:** `all`, `structure`

**Fixable:** Yes

## Anti-pattern

Join is a sub query in a `FROM` clause. This can make the query harder to read and maintain.

```sql
select
    a.x, a.y, b.z
from a
join (
    select x, z from b
) using(x)
```

## Best practice

Use a Common Table Expression (CTE) to define the subquery and then join it to the main query.

```sql
with c as (
    select x, z from b
)
select
    a.x, a.y, c.z
from a
join c using(x)
```


### structure.column_order

Select wildcards then simple targets before calculations and aggregates.

**Code:** `ST06`

**Groups:** `all`, `structure`

**Fixable:** Yes

**Anti-pattern**

```sql
select
    a,
    *,
    row_number() over (partition by id order by date) as y,
    b
from x
```

**Best practice**

Order `select` targets in ascending complexity

```sql
select
    *,
    a,
    b,
    row_number() over (partition by id order by date) as y
from x
```

### structure.using

Prefer specifying join keys instead of using ``USING``.

**Code:** `ST07`

**Groups:** `all`, `structure`

**Fixable:** Yes

**Anti-pattern**

```sql
SELECT
    table_a.field_1,
    table_b.field_2
FROM
    table_a
INNER JOIN table_b USING (id)
```

**Best practice**

Specify the keys directly

```sql
SELECT
    table_a.field_1,
    table_b.field_2
FROM
    table_a
INNER JOIN table_b
    ON table_a.id = table_b.id
```
**Dialects where this rule is skipped:** `clickhouse`

### structure.distinct

Looking for DISTINCT before a bracket

**Code:** `ST08`

**Groups:** `all`, `core`, `structure`

**Fixable:** Yes

**Anti-pattern**

In this example, parentheses are not needed and confuse DISTINCT with a function. The parentheses can also be misleading about which columns are affected by the DISTINCT (all the columns!).

```sql
SELECT DISTINCT(a), b FROM foo
```

**Best practice**

Remove parentheses to be clear that the DISTINCT applies to both columns.

```sql
SELECT DISTINCT a, b FROM foo
```


### structure.join_condition_order

Joins should list the table referenced earlier/later first.

**Code:** `ST09`

**Groups:** `all`, `structure`

**Fixable:** Yes

**Anti-pattern**

In this example, the tables that were referenced later are listed first
and the `preferred_first_table_in_join_clause` configuration
is set to `earlier`.

```sql
select
    foo.a,
    foo.b,
    bar.c
from foo
left join bar
    -- This subcondition does not list
    -- the table referenced earlier first:
    on bar.a = foo.a
    -- Neither does this subcondition:
    and bar.b = foo.b
```

**Best practice**

List the tables that were referenced earlier first.

```sql
select
    foo.a,
    foo.b,
    bar.c
from foo
left join bar
    on foo.a = bar.a
    and foo.b = bar.b
```


**Configuration:**

| Option | Accepted value | Description | Default |
|--------|----------------|-------------|---------|
| `preferred_first_table_in_join_clause` | one of: earlier, later | Whether a join condition should list the table referenced earlier or later first. | `earlier` |

```ini
[sqruff:rules:structure.join_condition_order]
preferred_first_table_in_join_clause = earlier
```

### structure.constant_expression

Redundant constant expression.

**Code:** `ST10`

**Groups:** `all`, `structure`

**Fixable:** No

Including an expression that always evaluates to either `TRUE` or `FALSE`
regardless of the input columns is unnecessary and makes statements harder
to read and understand.

**Anti-pattern**

```sql
SELECT *
FROM my_table
-- This following WHERE clause is redundant.
WHERE my_table.col = my_table.col
```

**Best practice**

```sql
SELECT *
FROM my_table
-- Replace with a condition that includes meaningful logic,
-- or remove the condition entirely.
WHERE my_table.col > 3
```


### structure.unused_join

Joined table not referenced in query.

**Code:** `ST11`

**Groups:** `all`, `structure`

**Fixable:** No

**Anti-pattern**

In this example, the table ``bar`` is included in the ``JOIN`` clause
but no columns from it are referenced elsewhere in the query.

```sql
SELECT
    foo.a,
    foo.b
FROM foo
LEFT JOIN bar ON foo.a = bar.a
```

**Best practice**

Remove the join, or use the table.

```sql
SELECT
    foo.a,
    foo.b,
    bar.c
FROM foo
LEFT JOIN bar ON foo.a = bar.a
```

In the (*very rare*) situations that it is logically necessary to include
a table in a join clause, but not otherwise refer to it (likely for
granularity reasons, or as a stepping stone to another table), we recommend
ignoring this rule for that specific line by using ``-- noqa: ST11`` at
the end of the line.


### structure.consecutive_semicolons

Remove consecutive semicolons.

**Code:** `ST12`

**Groups:** `all`, `structure`

**Fixable:** Yes

**Anti-pattern**

Multiple semicolons in a row, with only whitespace between them.

```sql
SELECT 1;;
```

**Best practice**

Use only a single semicolon.

```sql
SELECT 1;
```


### tsql.procedure_begin_end

Procedure body with multiple statements should be wrapped in BEGIN/END block.

**Code:** `TQ02`

**Groups:** `all`, `tsql`

**Fixable:** Yes

**Anti-pattern**

Procedure bodies with multiple statements should be wrapped in `BEGIN`/`END`
for clarity and consistency.

```sql
CREATE PROCEDURE Reporting.MultipleStatements
AS
SELECT * FROM Table1;
SELECT * FROM Table2;
```

**Best practice**

Wrap procedure bodies with multiple statements in `BEGIN`/`END` blocks.

```sql
CREATE PROCEDURE Reporting.MultipleStatements
AS
BEGIN
    SELECT * FROM Table1;
    SELECT * FROM Table2;
END
```


### tsql.empty_batch

Remove empty batches.

**Code:** `TQ03`

**Groups:** `all`, `tsql`

**Fixable:** Yes

**Anti-pattern**

Empty batches (containing only `GO` statements) should be removed.

```sql
CREATE TABLE dbo.test (
    testcol1 INT NOT NULL,
    testcol2 INT NOT NULL
);

GO

GO
```

**Best practice**

Remove empty batches.

```sql
CREATE TABLE dbo.test (
    testcol1 INT NOT NULL,
    testcol2 INT NOT NULL
);

GO
```


### tsql.prefer_as_alias

Use ANSI-style `AS` aliasing instead of `alias = expression`.

**Code:** `TQ04`

**Groups:** `all`, `tsql`

**Fixable:** Yes

T-SQL permits `alias = expression` in SELECT clauses. This opt-in rule
prefers the ANSI-style `expression AS alias` form. Set `force_enable = true`
to enable it for the T-SQL dialect.

**Anti-pattern**

```sql
SELECT help3 = 'hello';
```

**Best practice**

```sql
SELECT 'hello' AS help3;
```

