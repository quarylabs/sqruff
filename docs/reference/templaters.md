# Templaters

Templaters allow you to format/lint non-standard SQL code with sqruff that is transformed in some application setting.
An example of this may be SQL code that is templated with dynamic parameters, for example the below `:id` is replaced at
runtime.

```sql
SELECT id, name
FROM users
WHERE id = :id
```

The templater is set in the config file as follows:

```ini
[sqruff]
templater = raw
```

## Templaters Index

Sqruff comes with the following templaters out of the box:

- [raw](#raw)
- [placeholder](#placeholder)
- [python](#python)
- [jinja](#jinja)
- [dbt](#dbt)
- [sqlmesh](#sqlmesh)

## Details

### raw

The raw templater simply returns the input string as the output string. It passes through the input string unchanged and is useful if you need no templating. It is the default templater.

### placeholder

Libraries such as SQLAlchemy or Psycopg use different parameter placeholder styles to mark where a parameter has to be inserted in the query.

For example a query in SQLAlchemy can look like this:

```sql
SELECT * FROM table WHERE id = :myid
```

At runtime :myid will be replace by a value provided by the application and escaped as needed, but this is not standard SQL and cannot be parsed as is.

In order to parse these queries is then necessary to replace these placeholders with sample values, and this is done with the placeholder templater.

Placeholder templating can be enabled in the config using:

```ini
[sqruff]
templater = placeholder
```

A few common styles are supported:

```sql
 -- colon
 WHERE bla = :my_name

 -- colon_nospaces
 -- (use with caution as more prone to false positives)
 WHERE bla = table:my_name

 -- colon_optional_quotes
 SELECT :"column" FROM :table WHERE bla = :'my_name'

 -- numeric_colon
 WHERE bla = :2

 -- pyformat
 WHERE bla = %(my_name)s

 -- dollar
 WHERE bla = $my_name or WHERE bla = ${my_name}

 -- databricks (notebook widgets and dashboard parameters)
 WHERE bla = ${my_name} or WHERE bla = $my_name or
     WHERE bla = ${dotted.name} or WHERE bla = {{ dashboard_param }} or
     WHERE bla = ${}  -- empty widget, filled by position like question_mark

 -- dollar_surround (DbUp compatible variable)
 WHERE bla = $my_name$

 -- question_mark
 WHERE bla = ?

 -- numeric_dollar
 WHERE bla = $3 or WHERE bla = ${3}

 -- percent
 WHERE bla = %s

 -- ampersand
 WHERE bla = &s or WHERE bla = &{s} or USE DATABASE MARK_{ENV}

 -- apache_camel
 WHERE bla = :#${qwe}

 -- at
 WHERE bla = @my_name
```

The can be configured by setting `param_style` in the config file. For example:

```ini
[sqruff:templater:placeholder]
param_style = colon
my_name = 'john'
```

then you can set sample values for each parameter, like my_name above. Notice that the value needs to be escaped as it will be replaced as a string during parsing. When the sample values aren't provided, the templater will use parameter names themselves by default.

When parameters are positional, like question_mark, then their name is simply the order in which they appear, starting with 1.

```ini
[sqruff:templater:placeholder]
param_style = question_mark
1 = 'john'
```

In case you nbeed a parameter style different from the ones provided, you can set `param_regex` in the config file. For example:

```ini
[sqruff:templater:placeholder]
param_regex = __(?P<param_name>[\w_]+)__
my_name = 'john'
```

N.B. quotes around param_regex in the config are interpreted literally by the templater. e.g. param_regex='__(?P<param_name>[w_]+)__' matches '__some_param__' not __some_param__

the named parameter param_name will be used as the key to replace, if missing, the parameter is assumed to be positional and numbers are used instead.

Also consider making a pull request to the project to have your style added, it may be useful to other people and simplify your configuration.

### python

**Note:** This templater currently does not work by default in the CLI and needs custom set up to work.

The Python templater uses native Python f-strings. An example would be as follows:

```sql
SELECT * FROM {blah}
```

With the following config:

```
[sqruff]
templater = python

[sqruff:templater:python:context]
blah = foo
```

Before parsing the sql will be transformed to:

```sql
SELECT * FROM foo
```

### Complex Python variable templating

[Python string formatting](https://docs.python.org/3/library/string.html#format-string-syntax)
supports accessing object attributes through dot notation, such as `{foo.bar}`.
Because Python objects cannot be created in configuration files, sqruff interprets
any variable containing a `.` as a dictionary lookup on the magic fixed context key
`sqlfluff`:

```sql
-- This SQL...
SELECT * FROM {foo.bar}

-- ...is interpreted as this.
SELECT * FROM {sqlfluff[foo.bar]}
```

Populate that lookup with the following configuration:

```ini
[sqruff:templater:python:context]
sqlfluff = {"foo.bar": "abc"}
```

### jinja

The jinja templater uses the Jinja2 templating engine to process SQL files with dynamic content. This is useful for SQL that uses variables, loops, conditionals, and macros.

**Note:** This templater requires Python and the sqruff Python package. Install it with:

```bash
pip install sqruff
```

Alternatively, build sqruff from source with the `python` feature enabled.

## Activation

Enable the jinja templater in your `.sqruff` config file:

```ini
[sqruff]
templater = jinja
```

## Configuration Options

To lint templates with undefined variables or missing includes, use the core
`ignore` option, as in SQLFluff:

```ini
[sqruff]
templater = jinja
ignore = templating
```

Configuration options are set in the `[sqruff:templater:jinja]` section:

```ini
[sqruff:templater:jinja]
# Apply dbt builtins (ref, source, config, etc.) - enabled by default
apply_dbt_builtins = True

# Paths to load macros from (comma-separated list of directories/files)
load_macros_from_path = ./macros

# Paths beneath the macro load paths to exclude
exclude_macros_from_path = ./macros/excluded

# Paths for Jinja2 FileSystemLoader to search for templates
loader_search_path = ./templates

# Path to a Python library to make available in the Jinja environment
library_path = ./my_library

# Legacy alias for the core ignore = templating option
ignore_templating = False

# Custom Jinja delimiters (optional, defaults shown)
# variable_start_string = {{
# variable_end_string = }}
# block_start_string = {%
# block_end_string = %}
# comment_start_string = {#
# comment_end_string = #}
```

## Jinja Macro Paths

`load_macros_from_path` loads macros from the configured files and directories,
including their subdirectories, into the Jinja global namespace.
`exclude_macros_from_path` accepts paths in the same format and skips matching
macro files. This is useful when a macro tree contains custom Jinja tags that
sqruff should not parse.

## Jinja Loader Search Path

`loader_search_path` accepts a comma-separated list of directories for Jinja
[`include`](https://jinja.palletsprojects.com/en/stable/templates/#include) and
[`import`](https://jinja.palletsprojects.com/en/stable/templates/#import)
statements. Locations are relative to the configuration file. For example:

```ini
[sqruff:templater:jinja]
loader_search_path = included_templates,other_templates
```

The configured directories and their subdirectories are available to Jinja.
Given `included_templates/subdir/my_template.sql`, include it relative to its
configured search root:

```jinja
{% include 'subdir/my_template.sql' %}
```

Macros found only through `loader_search_path` are not loaded into the global
namespace. Import them explicitly when needed.

## Custom Jinja Delimiters

By default, Jinja uses `{{ }}` for variables, `{% %}` for blocks, and `{# #}`
for comments. Some tools use different delimiters — for example, Snowflake CLI
uses `<% varname %>` for variable substitution. The templater exposes Jinja's
delimiter options so you can lint files that use non-standard delimiters:

```ini
[sqruff:templater:jinja]
variable_start_string = <%
variable_end_string = %>
```

All six Jinja delimiter options are supported:

- `variable_start_string` / `variable_end_string` (default: `{{ }}`)
- `block_start_string` / `block_end_string` (default: `{% %}`)
- `comment_start_string` / `comment_end_string` (default: `{# #}`)

Each can be set independently. Unset options fall back to Jinja defaults.

## Template Variables (Context)

Define template variables in the `[sqruff:templater:jinja:context]` section:

```ini
[sqruff:templater:jinja:context]
my_variable = some_value
table_name = users
environment = production
```

These variables can then be used in your SQL files:

```sql
SELECT * FROM {{ table_name }}
WHERE environment = '{{ environment }}'
```

## Example

Given the following SQL file with Jinja templating:

```sql
{% set columns = ['id', 'name', 'email'] %}

SELECT
    {% for col in columns %}
    {{ col }}{% if not loop.last %},{% endif %}
    {% endfor %}
FROM users
```

The jinja templater will expand this to valid SQL before linting.

## dbt Builtins

When `apply_dbt_builtins` is enabled (the default), common dbt functions like `ref()`, `source()`, and `config()` are available as dummy implementations. This allows linting dbt-style SQL without a full dbt project setup. The same setting enables dbt's `test` and `materialization` blocks. A block such as `{% materialization my_view, adapter='snowflake' %}` defines a macro named `materialization_my_view_snowflake`. The adapter defaults to `default` and the supported languages default to `['sql']`.

Use `fromjson(string, default=None)` to read JSON and `tojson(value, default=None, sort_keys=False)` to serialize values. Both return the supplied default on a value error. Invalid argument types raise a type error.

```sql
{% set columns = fromjson('["a", "b"]') %}
SELECT {{ columns | join(', ') }} FROM my_table
```

For full dbt support, use the `dbt` templater instead.

## Library Filters

In addition to variables and macros, the library configured via `library_path` can expose [Jinja filters](https://jinja.palletsprojects.com/en/3.1.x/templates/#filters) to the Jinja environment.

This is achieved by setting a global variable named `SQLFLUFF_JINJA_FILTERS`. `SQLFLUFF_JINJA_FILTERS` is a dictionary where:

- dictionary keys map to the Jinja filter name
- dictionary values map to the Python callable

For example, to make the Airflow filter `ds` available, add the following to the `__init__.py` of the library:

```python
# https://github.com/apache/airflow/blob/main/airflow/templates.py#L50
def ds_filter(value: datetime.date | datetime.time | None) -> str | None:
    """Date filter."""
    if value is None:
        return None
    return value.strftime("%Y-%m-%d")

SQLFLUFF_JINJA_FILTERS = {"ds": ds_filter}
```

Now, `ds` can be used in SQL:

```sql
SELECT "{{ "2000-01-01" | ds }}";
```

### dbt

The dbt templater processes dbt models by compiling them using the dbt-core library. This provides full dbt functionality including proper resolution of `ref()`, `source()`, macros, and other dbt features.

**Note:** This templater requires Python with dbt-core and the sqruff Python package. Install them with:

```bash
pip install sqruff dbt-core
```

You'll also need the appropriate dbt adapter for your database (e.g., `dbt-snowflake`, `dbt-bigquery`, `dbt-postgres`).

Alternatively, build sqruff from source with the `python` feature enabled.

## Activation

Enable the dbt templater in your `.sqruff` config file:

```ini
[sqruff]
templater = dbt
encoding = utf-8
```

Set `encoding = utf-8` explicitly when using `sqruff fix` with dbt. The dbt
templater reads project files through dbt, while sqruff writes fixed files using
its configured encoding. This avoids relying on autodetection and can prevent
`UnicodeDecodeError` when dbt reads a file after sqruff fixes it.

## Configuration Options

Configuration options are set in the `[sqruff:templater:dbt]` section:

```ini
[sqruff:templater:dbt]
# Path to your dbt project directory (defaults to dbt environment or current directory)
project_dir = ./my_dbt_project

# Path to your dbt profiles directory (default: ~/.dbt)
profiles_dir = ~/.dbt

# Specify a profile name (optional, uses default from dbt_project.yml)
profile = my_profile

# Specify a target name (optional, uses default from profiles.yml)
target = dev

# Skip files that raise fatal dbt compilation errors (default: true)
dbt_skip_compilation_error = true
```

When a dbt option is unset, sqruff checks `DBT_ENGINE_*` and then the legacy
`DBT_*` environment variable; explicit sqruff configuration takes precedence.
This applies to `PROJECT_DIR`, `PROFILES_DIR`, `PROFILE`, `TARGET`, and
`TARGET_PATH`. For example, `DBT_ENGINE_PROFILES_DIR` takes precedence over
`DBT_PROFILES_DIR`.

Fatal dbt compilation errors skip the affected file by default; set
`dbt_skip_compilation_error = false` to report them as templater errors instead.

## dbt Variables

Pass dbt variables via the context section. These are equivalent to using `--vars` on the command line:

```ini
[sqruff:templater:dbt:context]
my_var = some_value
start_date = 2024-01-01
```

These variables are then accessible in your dbt models via `{{ var('my_var') }}`.

## Requirements

For the dbt templater to work correctly, you need:

1. A valid dbt project with `dbt_project.yml`
2. A `profiles.yml` file with database connection details
3. A compiled dbt manifest (run `dbt compile` or `dbt run` first)

## How It Works

The dbt templater:

1. Loads your dbt project configuration and manifest
2. Identifies the model corresponding to each SQL file
3. Compiles the model using dbt's compiler (resolving refs, sources, macros)
4. Returns the compiled SQL for linting

## Ephemeral Models

The templater automatically handles ephemeral model dependencies by processing them in the correct order. Files are sequenced based on their dependency graph to ensure proper compilation.

## Database Connection

Note that dbt may need to connect to your database during compilation (e.g., for `run_query` macros or adapter-specific operations). Ensure your database credentials are correctly configured in `profiles.yml`.

If you encounter connection errors, try running `dbt debug` to verify your setup.

## Example

With the dbt templater enabled, a model like:

```sql
SELECT *
FROM {{ ref('stg_users') }}
WHERE created_at > '{{ var("start_date") }}'
```

Will be compiled to something like:

```sql
SELECT *
FROM "database"."schema"."stg_users"
WHERE created_at > '2024-01-01'
```

The linter then operates on this compiled SQL.

### sqlmesh

The SQLMesh templater processes SQLMesh model files using their project context. Install the Python-enabled sqruff package and SQLMesh with `pip install 'sqruff[sqlmesh]'`.

Enable it with `templater = sqlmesh` in the `[sqruff]` section. Configure the optional `project_dir`, `config`, and `gateway` keys under `[sqruff:templater:sqlmesh]`; `SQLMESH_PROJECT_DIR` or the working directory is used when `project_dir` is unset.

For plain SQL models, sqruff strips the `MODEL (...)` header and lints the remaining SQL with exact source positions without loading SQLMesh. Inline macros are substituted while preserving literal source regions where possible. Structural macros and Jinja queries are rendered through SQLMesh and mapped conservatively as templated regions.
