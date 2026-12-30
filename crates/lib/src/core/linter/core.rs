use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use crate::Formatter;
use crate::core::config::FluffConfig;
use crate::core::linter::common::{
    BatchRenderedResult, NewlineMap, ParsedString, ParsedVariant, RenderedFile,
};
use crate::core::linter::discovery::{PathDiscoveryOptions, paths_from_path_with_options};
use crate::core::linter::linted_file::LintedFile;
use crate::core::linter::linting_result::LintingResult;
use crate::core::rules::noqa::IgnoreMask;
use crate::core::rules::{ErasedRule, Exception, LintPhase, RulePack, RuleSet};
use crate::rules::get_ruleset;
use crate::templaters::{ProcessingMode, Templater, TemplaterKind};
use hashbrown::{HashMap, HashSet};
use itertools::Itertools;
use rayon::iter::{IntoParallelRefIterator as _, ParallelIterator as _};
use smol_str::{SmolStr, ToSmolStr};
use sqruff_lib_core::dialects::Dialect;
use sqruff_lib_core::dialects::syntax::{SyntaxKind, SyntaxSet};
use sqruff_lib_core::errors::{
    SQLBaseError, SQLFluffUserError, SQLLexError, SQLLintError, SQLParseError, SQLTemplaterError,
};
use sqruff_lib_core::linter::compute_anchor_edit_info;
use sqruff_lib_core::parser::Parser;
use sqruff_lib_core::parser::segments::{ErasedSegment, Tables};
use sqruff_lib_core::templaters::TemplatedFile;
use sqruff_lib_core::value::Value;

pub struct Linter {
    config: FluffConfig,
    formatter: Option<Arc<dyn Formatter>>,
    templater: &'static dyn Templater,
    // Share the registry, but configure a separate rulepack for each child.
    ruleset: Arc<OnceLock<RuleSet>>,
    rulepack: OnceLock<RulePack>,

    /// include_parse_errors is a flag to indicate whether to include parse errors in the output
    include_parse_errors: bool,
}

impl Linter {
    pub fn new(
        config: FluffConfig,
        formatter: Option<Arc<dyn Formatter>>,
        templater: Option<&'static dyn Templater>,
        include_parse_errors: bool,
    ) -> Result<Linter, String> {
        let templater: &'static dyn Templater = match templater {
            Some(templater) => templater,
            None => Linter::get_templater(&config)?,
        };
        Ok(Linter {
            config,
            formatter,
            templater,
            ruleset: Arc::new(OnceLock::new()),
            rulepack: OnceLock::new(),
            include_parse_errors,
        })
    }

    pub fn get_templater(config: &FluffConfig) -> Result<&'static dyn Templater, String> {
        config.templater_kind().map(TemplaterKind::templater)
    }

    /// Lint strings directly.
    pub fn lint_string_wrapped(
        &mut self,
        sql: &str,
        fix: bool,
    ) -> Result<LintedFile, SQLFluffUserError> {
        let filename = "<string input>".to_owned();
        self.lint_string(sql, Some(filename), fix)
    }

    /// Parse a string.
    pub fn parse_string(
        &self,
        tables: &Tables,
        sql: &str,
        filename: Option<String>,
    ) -> Result<ParsedString, SQLFluffUserError> {
        if let Some(linter) = self.with_file_config(filename.as_deref())? {
            return linter.parse_string(tables, sql, filename);
        }
        if let Some(linter) = self.with_inline_config(sql)? {
            return linter.parse_string_with_config(tables, sql, filename);
        }
        self.parse_string_with_config(tables, sql, filename)
    }

    fn with_config(&self, config: FluffConfig) -> Result<Self, SQLFluffUserError> {
        let mut child = Self::new(
            config,
            self.formatter.clone(),
            None,
            self.include_parse_errors,
        )
        .map_err(SQLFluffUserError::new)?;
        child.ruleset = Arc::clone(&self.ruleset);
        Ok(child)
    }

    fn with_file_config(&self, filename: Option<&str>) -> Result<Option<Self>, SQLFluffUserError> {
        let Some(filename) = filename.filter(|name| !name.starts_with('<')) else {
            return Ok(None);
        };
        if !self.config.discovers_file_config() {
            return Ok(None);
        }
        let config = self.config.make_child_from_path(Path::new(filename))?;
        self.with_config(config).map(Some)
    }

    fn with_inline_config(&self, sql: &str) -> Result<Option<Self>, SQLFluffUserError> {
        let sql = sql.strip_prefix(NewlineMap::BOM).unwrap_or(sql);
        if !sql.lines().any(|line| {
            let line = line.trim();
            line.starts_with("-- sqlfluff:") || line.starts_with("-- sqruff:")
        }) {
            return Ok(None);
        }
        let mut config = self.config.clone();
        config.process_raw_file_for_config(sql)?;
        self.with_config(config).map(Some)
    }

    fn parse_string_with_config(
        &self,
        tables: &Tables,
        sql: &str,
        filename: Option<String>,
    ) -> Result<ParsedString, SQLFluffUserError> {
        let f_name = filename.unwrap_or_else(|| "<string>".to_string());
        let rendered = self.render_string(sql, f_name.clone(), &self.config)?;

        Ok(self.parse_rendered(tables, rendered))
    }

    /// Lint a string.
    pub fn lint_string(
        &self,
        sql: &str,
        filename: Option<String>,
        fix: bool,
    ) -> Result<LintedFile, SQLFluffUserError> {
        if let Some(linter) = self.with_file_config(filename.as_deref())? {
            return linter.lint_string(sql, filename, fix);
        }
        let scoped = self.with_inline_config(sql)?;
        let linter = scoped.as_ref().unwrap_or(self);
        let tables = Tables::default();
        let parsed = linter.parse_string_with_config(&tables, sql, filename)?;
        linter.lint_parsed(&tables, parsed, fix)
    }

    /// ignorer is an optional argument that takes in a function that returns a bool based on the
    /// path passed to it. If the function returns true, the path is ignored.
    pub fn lint_paths(
        &mut self,
        paths: Vec<PathBuf>,
        fix: bool,
        ignorer: &(dyn Fn(&Path) -> bool + Send + Sync),
    ) -> Result<LintingResult, SQLFluffUserError> {
        self.lint_paths_with_ignore_files(paths, fix, ignorer, true)
    }

    /// Lint paths, optionally applying ignore files during discovery.
    pub fn lint_paths_with_ignore_files(
        &mut self,
        mut paths: Vec<PathBuf>,
        fix: bool,
        ignorer: &(dyn Fn(&Path) -> bool + Send + Sync),
        ignore_files: bool,
    ) -> Result<LintingResult, SQLFluffUserError> {
        if paths.is_empty() {
            paths.push(std::env::current_dir().unwrap());
        }

        let mut expanded_paths = Vec::new();

        for path in paths {
            expanded_paths.extend(paths_from_path_with_options(
                path,
                PathDiscoveryOptions {
                    ignore_files: Some(ignore_files),
                    ignore_local_config: self.config.ignore_local_config(),
                    target_file_exts: self.config.sql_file_exts(),
                    ignorer: Some(ignorer),
                    ..Default::default()
                },
            ));
        }

        let paths: Vec<String> = expanded_paths
            .into_iter()
            .filter(|path| {
                let should_ignore = ignorer(Path::new(path));
                if should_ignore {
                    log::debug!(
                        "Filtering out ignored file '{}' from final processing list",
                        path
                    );
                }
                !should_ignore
            })
            .collect_vec();

        if self.config.discovers_file_config() {
            // Resolve once per directory and retain batching within each group.
            // BTreeMap keeps group/output order deterministic.
            let mut groups = std::collections::BTreeMap::<PathBuf, Vec<String>>::new();
            for path in paths {
                let parent = Path::new(&path)
                    .parent()
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                groups.entry(parent.to_path_buf()).or_default().push(path);
            }
            let mut files = Vec::new();
            let mut skipped = 0;
            for (directory, paths) in groups {
                let config = self.config.make_child_from_path(&directory)?;
                let linter = self.with_config(config)?;
                let result = linter.lint_files(paths, fix)?;
                skipped += result.files_skipped();
                files.extend(result);
            }
            return Ok(LintingResult::new_with_files_skipped(files, skipped));
        }
        self.lint_files(paths, fix)
    }

    fn lint_files(
        &self,
        paths: Vec<String>,
        fix: bool,
    ) -> Result<LintingResult, SQLFluffUserError> {
        let mut files_skipped = 0;
        let mut selected_paths = Vec::with_capacity(paths.len());
        for path in paths {
            if !self.skip_large_file(&path)? {
                selected_paths.push(path);
            } else {
                files_skipped += 1;
            }
        }
        let paths = selected_paths;

        let mut files = Vec::with_capacity(paths.len());

        match self.templater.processing_mode() {
            ProcessingMode::Parallel => {
                let results: Vec<_> = paths
                    .par_iter()
                    .map(|path| {
                        let (sql, scoped) = self.read_file(path)?;
                        let linter = scoped.as_ref().unwrap_or(self);
                        // An inline directive can select a templater that needs the Python
                        // GIL. The calling thread may hold it, so don't wait for it here.
                        if linter.templater.processing_mode() != ProcessingMode::Parallel {
                            return Ok(None);
                        }
                        linter.lint_source(&sql, path, fix).map(Some)
                    })
                    .collect();
                for (path, result) in paths.iter().zip(results) {
                    files.push(match result? {
                        Some(linted) => linted,
                        None => self.lint_file(path, fix)?,
                    });
                }
            }
            ProcessingMode::Batch => {
                // Use batch processing for templaters that support it (e.g., dbt).
                // This allows sharing expensive initialization (manifest loading) across files.
                let batch_results = self.render_files_batch(&paths);
                for result in batch_results {
                    match result {
                        BatchRenderedResult::Rendered(rendered) => {
                            let scoped = self.with_file_inline_config(
                                &rendered.source_str,
                                &rendered.filename,
                            )?;
                            let linter = scoped.as_ref().unwrap_or(self);
                            files.push(linter.lint_rendered(rendered, fix)?);
                        }
                        BatchRenderedResult::Skipped { filename, reason } => {
                            files_skipped += 1;
                            if let Some(formatter) = &self.formatter {
                                formatter.dispatch_file_skip(&filename, &reason);
                            }
                        }
                    }
                }
            }
            ProcessingMode::Sequential => {
                for path in &paths {
                    files.push(self.lint_file(path, fix)?);
                }
            }
        }

        Ok(LintingResult::new_with_files_skipped(files, files_skipped))
    }

    /// Read a file, and create a linter for it if it has inline configuration.
    fn read_file(&self, path: &str) -> Result<(String, Option<Self>), SQLFluffUserError> {
        let sql = std::fs::read_to_string(path).unwrap();
        let scoped = self.with_file_inline_config(&sql, path)?;
        Ok((sql, scoped))
    }

    fn with_file_inline_config(
        &self,
        sql: &str,
        path: &str,
    ) -> Result<Option<Self>, SQLFluffUserError> {
        self.with_inline_config(sql)
            .map_err(|error| SQLFluffUserError::new(format!("{path}: {}", error.value)))
    }

    fn lint_file(&self, path: &str, fix: bool) -> Result<LintedFile, SQLFluffUserError> {
        let (sql, scoped) = self.read_file(path)?;
        scoped.as_ref().unwrap_or(self).lint_source(&sql, path, fix)
    }

    fn lint_source(
        &self,
        sql: &str,
        path: &str,
        fix: bool,
    ) -> Result<LintedFile, SQLFluffUserError> {
        let rendered = self.render_source(sql, path.to_owned());
        self.lint_rendered(rendered, fix)
    }

    fn skip_large_file(&self, path: &str) -> Result<bool, SQLFluffUserError> {
        let byte_limit = self.large_file_limit("large_file_skip_byte_limit")?;
        if let Some(limit) = byte_limit {
            let size = std::fs::metadata(path)
                .map_err(|error| {
                    SQLFluffUserError::new(format!("Cannot read file size for {path}: {error}"))
                })?
                .len();
            if i128::from(size) > limit {
                let reason = format!(
                    "File is {size} bytes, exceeding large_file_skip_byte_limit of {limit} bytes."
                );
                log::warn!("Skipping {path}: {reason}");
                if let Some(formatter) = &self.formatter {
                    formatter.dispatch_file_skip(path, &reason);
                }
                return Ok(true);
            }
        }

        let char_limit = self.large_file_limit("large_file_skip_char_limit")?;
        if let Some(limit) = char_limit {
            log::warn!(
                "The config value large_file_skip_char_limit is deprecated; use the more \
                 efficient large_file_skip_byte_limit instead."
            );
            let contents = std::fs::read_to_string(path).map_err(|error| {
                SQLFluffUserError::new(format!("Cannot read file contents for {path}: {error}"))
            })?;
            let size = contents.chars().count();
            if size as i128 > limit {
                let reason = format!(
                    "File is {size} characters, exceeding large_file_skip_char_limit of {limit} \
                     characters."
                );
                log::warn!("Skipping {path}: {reason}");
                if let Some(formatter) = &self.formatter {
                    formatter.dispatch_file_skip(path, &reason);
                }
                return Ok(true);
            }
        }

        Ok(false)
    }

    fn large_file_limit(&self, key: &str) -> Result<Option<i128>, SQLFluffUserError> {
        let value = &self.config.raw["core"][key];
        if !value.to_bool() {
            return Ok(None);
        }
        let invalid = || {
            SQLFluffUserError::new(format!(
                "{key} cannot be converted to an integer: {value:?}"
            ))
        };
        let limit = match value {
            Value::Int(value) => i128::from(*value),
            Value::String(value) => value.trim().parse::<i128>().map_err(|_| invalid())?,
            Value::Bool(value) => i128::from(*value),
            Value::Float(value) if value.is_finite() => value.trunc() as i128,
            _ => return Err(invalid()),
        };
        Ok(Some(limit))
    }

    pub fn get_rulepack(&self) -> Result<RulePack, SQLFluffUserError> {
        self.ruleset
            .get_or_init(get_ruleset)
            .get_rulepack(&self.config)
    }

    /// Install and configure a ruleset before this linter's rules are initialized.
    /// Returns an error if rules have already been installed or used for linting.
    pub fn set_ruleset(&self, rule_set: &RuleSet) -> Result<(), SQLFluffUserError> {
        let rulepack = rule_set.get_rulepack(&self.config)?;
        self.ruleset.set(rule_set.clone()).map_err(|_| {
            SQLFluffUserError::new(
                "Cannot set rules after the linter's rules have been initialized".to_string(),
            )
        })?;
        // Another reader may already have configured this same registry.
        let _ = self.rulepack.set(rulepack);
        Ok(())
    }

    pub fn render_file(&self, fname: String) -> RenderedFile {
        let in_str = std::fs::read_to_string(&fname).unwrap();
        self.render_source(&in_str, fname)
    }

    fn render_source(&self, in_str: &str, fname: String) -> RenderedFile {
        match self.render_string(in_str, fname.clone(), &self.config) {
            Ok(rendered) => rendered,
            Err(err) => {
                log::error!("Failed to template file {}: {:?}", fname, err);
                let (source_str, newline_map) = Self::normalise_newlines(in_str);
                let source_str = source_str.into_owned();
                RenderedFile {
                    templated_file: TemplatedFile::new(
                        source_str.clone(),
                        fname.clone(),
                        None,
                        None,
                        None,
                    )
                    .expect("Creating raw TemplatedFile should not fail"),
                    alternate_templated_files: Vec::new(),
                    templater_violations: vec![SQLTemplaterError::new(format!(
                        "Failed to template file {fname}: {err}"
                    ))],
                    filename: fname,
                    source_str,
                    newline_map,
                }
            }
        }
    }

    /// Render multiple files in a batch using the templater's batch processing.
    ///
    /// This is more efficient for templaters like dbt that have expensive
    /// initialization (manifest loading) that can be shared across files.
    pub fn render_files_batch(&self, fnames: &[String]) -> Vec<BatchRenderedResult> {
        if fnames.is_empty() {
            return Vec::new();
        }

        // Check dialect before processing
        if let Some(_error) = self.config.verify_dialect_specified() {
            // Return error rendered files for all files
            return fnames
                .iter()
                .map(|fname| {
                    let source_str = std::fs::read_to_string(fname).unwrap_or_default();
                    BatchRenderedResult::Rendered(RenderedFile {
                        templated_file: TemplatedFile::new(
                            source_str.clone(),
                            fname.clone(),
                            None,
                            None,
                            None,
                        )
                        .expect("Creating raw TemplatedFile should not fail"),
                        alternate_templated_files: Vec::new(),
                        templater_violations: vec![],
                        filename: fname.clone(),
                        source_str,
                        newline_map: NewlineMap::default(),
                    })
                })
                .collect();
        }

        // Read all files and prepare for batch processing
        let files: Vec<(String, String, NewlineMap)> = fnames
            .iter()
            .map(|fname| {
                let content = std::fs::read_to_string(fname).unwrap_or_default();
                let (normalized, newline_map) = Self::normalise_newlines(&content);
                (normalized.into_owned(), fname.clone(), newline_map)
            })
            .collect();

        // Convert to slice of references for the process method
        let file_refs: Vec<(&str, &str)> = files
            .iter()
            .map(|(content, fname, _)| (content.as_str(), fname.as_str()))
            .collect();

        // Process all files in batch
        let results =
            self.templater
                .process_with_variants(&file_refs, &self.config, &self.formatter);

        // Convert results to BatchRenderedResults, preserving order
        results
            .into_iter()
            .zip(files)
            .map(|(result, (source_str, fname, newline_map))| match result {
                Ok(mut templated_files) if !templated_files.is_empty() => {
                    let variant_limit = self
                        .config
                        .get("render_variant_limit", "core")
                        .as_int()
                        .unwrap_or(5)
                        .max(1) as usize;
                    templated_files.truncate(variant_limit);
                    BatchRenderedResult::Rendered(RenderedFile {
                        templated_file: templated_files.remove(0),
                        alternate_templated_files: templated_files,
                        templater_violations: vec![],
                        filename: fname,
                        source_str,
                        newline_map,
                    })
                }
                Ok(_) => BatchRenderedResult::Rendered(RenderedFile {
                    templated_file: TemplatedFile::new(
                        source_str.clone(),
                        fname.clone(),
                        None,
                        None,
                        None,
                    )
                    .expect("Creating raw TemplatedFile should not fail"),
                    alternate_templated_files: Vec::new(),
                    templater_violations: vec![SQLTemplaterError::new(format!(
                        "Templater returned no variants for file {fname}"
                    ))],
                    filename: fname,
                    source_str,
                    newline_map,
                }),
                Err(err) => {
                    let err_str = err.to_string();
                    if let Some(reason) = err_str.strip_prefix("SKIP:") {
                        return BatchRenderedResult::Skipped {
                            filename: fname,
                            reason: reason.to_string(),
                        };
                    }
                    log::error!("Failed to template file {}: {:?}", fname, err);
                    // Return a minimal RenderedFile with the templater error as a
                    // violation. This prevents linting the raw source (which contains
                    // template syntax like {{ }}) and producing false positive LT01
                    // spacing errors.
                    BatchRenderedResult::Rendered(RenderedFile {
                        templated_file: TemplatedFile::new(
                            source_str.clone(),
                            fname.clone(),
                            None,
                            None,
                            None,
                        )
                        .expect("Creating raw TemplatedFile should not fail"),
                        alternate_templated_files: Vec::new(),
                        templater_violations: vec![SQLTemplaterError::new(format!(
                            "Failed to template file {fname}: {err}"
                        ))],
                        filename: fname,
                        source_str,
                        newline_map,
                    })
                }
            })
            .collect()
    }

    pub fn lint_rendered(
        &self,
        rendered: RenderedFile,
        fix: bool,
    ) -> Result<LintedFile, SQLFluffUserError> {
        let tables = Tables::default();
        let parsed = self.parse_rendered(&tables, rendered);
        self.lint_parsed(&tables, parsed, fix)
    }

    pub fn lint_parsed(
        &self,
        tables: &Tables,
        parsed_string: ParsedString,
        fix: bool,
    ) -> Result<LintedFile, SQLFluffUserError> {
        let tree_is_unparsable = |tree: &ErasedSegment| {
            tree.is_type(SyntaxKind::Unparsable)
                || tree.descendant_type_set().contains(SyntaxKind::Unparsable)
        };
        let ParsedString {
            tree,
            violations: primary_violations,
            templated_file,
            filename,
            newline_map,
            alternate_variants,
            ..
        } = parsed_string;
        let mut variants = vec![ParsedVariant {
            tree,
            violations: primary_violations,
            templated_file,
        }];
        variants.extend(alternate_variants);

        // The first variant with a parse tree is the root. Parse errors from
        // other branches must not invalidate it.
        let root_index = variants.iter().position(|variant| variant.tree.is_some());
        let has_parse_or_templating_errors = root_index.is_none_or(|index| {
            !variants[index].violations.is_empty()
                || variants[index]
                    .tree
                    .as_ref()
                    .is_some_and(tree_is_unparsable)
        });
        let mut source_patch_buffers = Vec::new();
        let (templated_file, mut violations, ignore_mask) = if let Some(root_index) = root_index {
            let root = variants.remove(root_index);
            let tree = root.tree.expect("Root variant must have a parse tree");
            let (fixed_tree, ignore_mask, linting_errors) =
                self.lint_fix_parsed(tables, tree, &root.templated_file, fix)?;
            let mut violations = root.violations;
            violations.extend(linting_errors.into_iter().map_into());
            if fix {
                source_patch_buffers.push(LintedFile::generate_source_patches(
                    fixed_tree.iter_patches(&root.templated_file),
                    &root.templated_file,
                ));
            }

            for alternate in variants {
                if let Some(tree) = alternate.tree {
                    let (fixed_tree, _, linting_errors) =
                        self.lint_fix_parsed(tables, tree, &alternate.templated_file, fix)?;
                    violations.extend(linting_errors.into_iter().map_into());
                    if fix {
                        source_patch_buffers.push(LintedFile::generate_source_patches(
                            fixed_tree.iter_patches(&alternate.templated_file),
                            &alternate.templated_file,
                        ));
                    }
                }
            }
            (root.templated_file, violations, ignore_mask)
        } else {
            let primary = variants.remove(0);
            let mut violations = primary.violations;
            for alternate in variants {
                violations.extend(alternate.violations);
            }
            (primary.templated_file, violations, None)
        };
        let patches = LintedFile::merge_source_patches(source_patch_buffers);

        // Filter violations with ignore mask
        if let Some(ignore_mask) = &ignore_mask {
            violations.retain(|violation| !ignore_mask.is_masked(violation, None, true));
        }

        // Surface warnings for `-- noqa:` directives that never masked anything,
        // when `warn_unused_ignores` is enabled.
        let warn_unused_ignores = self
            .config
            .get("warn_unused_ignores", "core")
            .as_bool()
            .unwrap_or(false);
        if warn_unused_ignores && let Some(ignore_mask) = &ignore_mask {
            violations.extend(ignore_mask.generate_warnings_for_unused());
        }

        let warnings = self
            .config
            .get("warnings", "core")
            .as_array()
            .unwrap_or_default();
        for violation in &mut violations {
            violation.warning_if_in(warnings.iter().filter_map(|warning| warning.as_string()));
        }

        let linted_file = LintedFile::new(
            filename,
            patches,
            templated_file,
            newline_map,
            violations,
            has_parse_or_templating_errors,
            ignore_mask,
        );

        if let Some(formatter) = &self.formatter {
            formatter.dispatch_file_violations(&linted_file);
        }

        Ok(linted_file)
    }

    pub fn lint_fix_parsed(
        &self,
        tables: &Tables,
        mut tree: ErasedSegment,
        templated_file: &TemplatedFile,
        fix: bool,
    ) -> Result<(ErasedSegment, Option<IgnoreMask>, Vec<SQLLintError>), SQLFluffUserError> {
        let mut initial_violations = Vec::new();
        let phases: &[_] = if fix {
            &[LintPhase::Main, LintPhase::Post]
        } else {
            &[LintPhase::Main]
        };
        let mut previous_versions: HashSet<(SmolStr, bool)> =
            [(tree.raw().to_smolstr(), false)].into_iter().collect();

        // If we are fixing then we want to loop up to the runaway_limit, otherwise just
        // once for linting.
        let loop_limit = if fix {
            self.config
                .get("runaway_limit", "core")
                .as_int()
                .expect("runaway_limit must be validated") as usize
        } else {
            1
        };
        // Look for comment segments which might indicate lines to ignore.
        let (ignore_mask, violations): (Option<IgnoreMask>, Vec<SQLBaseError>) = {
            let disable_noqa = self
                .config
                .get("disable_noqa", "core")
                .as_bool()
                .unwrap_or(false);
            let disable_noqa_except = self
                .config
                .get("disable_noqa_except", "core")
                .as_string()
                .filter(|value| !value.is_empty());
            if disable_noqa && disable_noqa_except.is_none() {
                (None, Vec::new())
            } else {
                let reference_map = Self::allowed_rule_ref_map(
                    self.rulepack()?.reference_map(),
                    disable_noqa_except,
                );
                let (ignore_mask, errors) = IgnoreMask::from_tree(&tree, &reference_map);
                (Some(ignore_mask), errors)
            }
        };

        initial_violations.extend(violations.into_iter().map_into());

        // Whether to suppress lint results whose anchor falls in a
        // template-generated (non-literal) region. Mirrors SQLFluff's
        // `remove_templated_errors`. Default true.
        let ignore_templated_areas = self
            .config
            .get("ignore_templated_areas", "core")
            .as_bool()
            .unwrap_or(true);
        let fix_even_unparsable = self
            .config
            .get("fix_even_unparsable", "core")
            .as_bool()
            .unwrap_or(false);

        let mut anchor_info = HashMap::default();

        for phase in phases {
            let loop_limit = if *phase == LintPhase::Main {
                loop_limit
            } else {
                2
            };
            let rules = self.rules()?;
            let filtered_rules;
            let mut rules_this_phase: &[ErasedRule] = if phases.len() > 1 {
                filtered_rules = rules
                    .iter()
                    .filter(|rule| rule.lint_phase() == *phase)
                    .cloned()
                    .collect_vec();
                &filtered_rules
            } else {
                rules
            };

            for loop_ in 0..loop_limit {
                let is_first_linter_pass = *phase == phases[0] && loop_ == 0;
                let mut changed = false;

                if is_first_linter_pass {
                    rules_this_phase = self.rules()?;
                }

                for rule in rules_this_phase {
                    anchor_info.clear();

                    // Performance: After first loop pass, skip rules that don't do fixes. Any
                    // results returned won't be seen by the user anyway (linting errors ADDED by
                    // rules changing SQL, are not reported back to the user - only initial linting
                    // errors), so there's absolutely no reason to run them.
                    if fix && !is_first_linter_pass && !rule.is_fix_compatible() {
                        continue;
                    }

                    let result = crate::core::rules::crawl(
                        rule,
                        tables,
                        &self.config.dialect,
                        templated_file,
                        tree.clone(),
                        &self.config,
                        &mut |mut result| {
                            // Suppress results anchored in template-generated
                            // regions unless the rule targets templated areas,
                            // matching SQLFluff's `remove_templated_errors`.
                            let suppress_templated_violation = ignore_templated_areas
                                && !rule.targets_templated()
                                && result.anchor_in_templated_section()
                                && !result.anchor_in_semantically_literal_templated_section();

                            if ignore_mask.as_ref().is_none_or(|ignore_mask| {
                                !ignore_mask.is_masked(&result, rule.into(), is_first_linter_pass)
                            }) {
                                if !suppress_templated_violation
                                    || (fix && !result.fixes.is_empty())
                                {
                                    compute_anchor_edit_info(
                                        &mut anchor_info,
                                        std::mem::take(&mut result.fixes),
                                    );
                                }

                                if is_first_linter_pass && !suppress_templated_violation {
                                    initial_violations.extend(result.to_linting_error(rule));
                                }
                            }
                        },
                    );

                    if let Err(Exception) = result {
                        if is_first_linter_pass {
                            initial_violations.push(
                                SQLLintError::new(
                                    "Unexpected exception. Could you open an issue at https://github.com/quarylabs/sqruff",
                                    tree.clone(),
                                    false,
                                ),
                            );
                        }

                        continue;
                    }

                    if fix && !anchor_info.is_empty() {
                        let parser: Parser = (&self.config).into();
                        let mut parse_context = (&parser).into();
                        let (new_tree, _, _, valid) = tree.apply_fixes_with_options(
                            &mut anchor_info,
                            &mut parse_context,
                            fix_even_unparsable,
                        );
                        if !valid {
                            log::warn!(
                                "Fixes for {} not applied, as they would result in an unparsable \
                                 file. Please report this as a bug with a minimal query which \
                                 demonstrates this warning.",
                                rule.code(),
                            );
                            continue;
                        }
                        let has_source_fixes = !new_tree.get_all_source_fixes().is_empty();

                        // For loop detection, we check raw and whether we have source_fixes.
                        // Source fixes don't change the tree raw, so once we have source_fixes
                        // and raw is unchanged, we're done.
                        let loop_check_tuple = (new_tree.raw().to_smolstr(), has_source_fixes);

                        if previous_versions.insert(loop_check_tuple) {
                            tree = new_tree;
                            changed = true;
                            continue;
                        }
                    }
                }

                if fix && !changed {
                    break;
                }
            }
        }

        Ok((tree, ignore_mask, initial_violations))
    }

    /// Template the file.
    pub fn render_string(
        &self,
        sql: &str,
        filename: String,
        config: &FluffConfig,
    ) -> Result<RenderedFile, SQLFluffUserError> {
        let (sql, newline_map) = Self::normalise_newlines(sql);

        if let Some(error) = config.verify_dialect_specified() {
            return Err(error);
        }

        let templater_violations = vec![];
        let mut results = self.templater.process_with_variants(
            &[(sql.as_ref(), filename.as_str())],
            config,
            &self.formatter,
        );

        match results.pop() {
            Some(Ok(mut templated_files)) if !templated_files.is_empty() => {
                let variant_limit = config
                    .get("render_variant_limit", "core")
                    .as_int()
                    .unwrap_or(5)
                    .max(1) as usize;
                templated_files.truncate(variant_limit);
                Ok(RenderedFile {
                    templated_file: templated_files.remove(0),
                    alternate_templated_files: templated_files,
                    templater_violations,
                    filename,
                    source_str: sql.to_string(),
                    newline_map,
                })
            }
            Some(Err(err)) => Err(SQLFluffUserError::new(format!(
                "Failed to template file {filename} with error {err:?}"
            ))),
            Some(Ok(_)) => Err(SQLFluffUserError::new(format!(
                "Templater returned no variants for file {filename}"
            ))),
            None => Err(SQLFluffUserError::new(format!(
                "Templater returned no results for file {filename}"
            ))),
        }
    }

    /// Parse a rendered file.
    pub fn parse_rendered(&self, tables: &Tables, rendered: RenderedFile) -> ParsedString {
        let templater_violations = rendered.templater_violations.clone();
        if !templater_violations.is_empty() {
            // If the templater reported violations (e.g., dbt/jinja templater
            // failed), skip parsing. This prevents false positive lint errors
            // (like LT01 spacing violations on `{{ }}` template syntax) that
            // would occur if we tried to parse the raw source as SQL.
            let violations: Vec<SQLBaseError> = templater_violations
                .into_iter()
                .map(SQLBaseError::from)
                .collect();
            return ParsedString {
                tree: None,
                violations,
                templated_file: rendered.templated_file,
                filename: rendered.filename,
                source_str: rendered.source_str,
                newline_map: rendered.newline_map,
                config: self.config.clone(),
                alternate_variants: Vec::new(),
            };
        }

        let alternate_variants = rendered
            .alternate_templated_files
            .into_iter()
            .map(|templated_file| self.parse_templated_variant(tables, templated_file))
            .collect();
        let primary = self.parse_templated_variant(tables, rendered.templated_file);

        ParsedString {
            tree: primary.tree,
            violations: primary.violations,
            templated_file: primary.templated_file,
            filename: rendered.filename,
            source_str: rendered.source_str,
            newline_map: rendered.newline_map,
            config: self.config.clone(),
            alternate_variants,
        }
    }

    fn parse_templated_variant(
        &self,
        tables: &Tables,
        templated_file: TemplatedFile,
    ) -> ParsedVariant {
        let mut violations = Vec::new();
        let tokens = if templated_file.is_templated() {
            let (t, lvs) =
                Self::lex_templated_file(tables, templated_file.clone(), &self.config.dialect);
            violations.extend(lvs.into_iter().map_into());
            t
        } else {
            None
        };

        let parsed: Option<ErasedSegment>;
        if let Some(token_list) = tokens {
            let (p, pvs) =
                Self::parse_tokens(tables, &token_list, &self.config, self.include_parse_errors);
            parsed = p;
            violations.extend(pvs.into_iter().map_into());
        } else {
            parsed = None;
        };

        ParsedVariant {
            tree: parsed,
            violations,
            templated_file,
        }
    }

    fn parse_tokens(
        tables: &Tables,
        tokens: &[ErasedSegment],
        config: &FluffConfig,
        include_parse_errors: bool,
    ) -> (Option<ErasedSegment>, Vec<SQLParseError>) {
        let parser: Parser = config.into();
        let mut violations: Vec<SQLParseError> = Vec::new();

        let parsed = match parser.parse(tables, tokens) {
            Ok(parsed) => parsed,
            Err(mut error) => {
                if error.segment.is_none() {
                    error.segment = tokens.iter().find(|segment| segment.is_code()).cloned();
                }
                violations.push(error);
                None
            }
        };

        if include_parse_errors && let Some(parsed) = &parsed {
            let unparsables = parsed.recursive_crawl(
                &SyntaxSet::single(SyntaxKind::Unparsable),
                true,
                &SyntaxSet::EMPTY,
                true,
            );

            violations.extend(unparsables.into_iter().map(|segment| SQLParseError {
                description: "Unparsable section".into(),
                segment: segment.into(),
            }));
        };

        (parsed, violations)
    }

    /// Lex a templated file.
    pub fn lex_templated_file(
        tables: &Tables,
        templated_file: TemplatedFile,
        dialect: &Dialect,
    ) -> (Option<Vec<ErasedSegment>>, Vec<SQLLexError>) {
        let mut violations: Vec<SQLLexError> = vec![];
        log::debug!("LEXING RAW ({})", templated_file.name());
        // Get the lexer
        let lexer = dialect.lexer();
        // Lex the file and log any problems
        let (tokens, lex_vs) = lexer.lex(tables, templated_file);

        violations.extend(lex_vs);

        if tokens.is_empty() {
            return (None, violations);
        }

        (tokens.into(), violations)
    }

    /// Normalise newlines to unix-style line endings.
    fn normalise_newlines(string: &str) -> (Cow<'_, str>, NewlineMap) {
        NewlineMap::normalise(string)
    }

    pub fn config(&self) -> &FluffConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut FluffConfig {
        self.rulepack = OnceLock::new();
        &mut self.config
    }

    fn rulepack(&self) -> Result<&RulePack, SQLFluffUserError> {
        if let Some(rulepack) = self.rulepack.get() {
            return Ok(rulepack);
        }
        let _ = self.rulepack.set(self.get_rulepack()?);
        Ok(self.rulepack.get().unwrap())
    }

    pub fn rules(&self) -> Result<&[ErasedRule], SQLFluffUserError> {
        Ok(&self.rulepack()?.rules)
    }

    pub fn allowed_rule_ref_map(
        reference_map: &HashMap<&'static str, HashSet<&'static str>>,
        disable_noqa_except: Option<&str>,
    ) -> HashMap<&'static str, HashSet<&'static str>> {
        let Some(disable_noqa_except) = disable_noqa_except else {
            return reference_map.clone();
        };

        let mut output_map = reference_map.clone();
        for special_rule in ["PRS", "LXR", "TMP"] {
            output_map.insert(special_rule, HashSet::from([special_rule]));
        }

        let mut allowed_rules = HashSet::new();
        for rule_ref in disable_noqa_except.split(',').map(str::trim) {
            let pattern = glob::Pattern::new(rule_ref).ok();
            for (reference, codes) in &output_map {
                if pattern
                    .as_ref()
                    .is_some_and(|pattern| pattern.matches(reference))
                {
                    allowed_rules.extend(codes.iter().copied());
                }
            }
        }

        output_map
            .into_iter()
            .map(|(reference, codes)| {
                let codes = codes.intersection(&allowed_rules).copied().collect();
                (reference, codes)
            })
            .collect()
    }

    pub fn formatter(&self) -> Option<&Arc<dyn Formatter>> {
        self.formatter.as_ref()
    }

    pub fn formatter_mut(&mut self) -> Option<&mut Arc<dyn Formatter>> {
        self.formatter.as_mut()
    }
}

#[cfg(test)]
mod tests {
    use hashbrown::HashMap;
    use sqruff_lib_core::dialects::syntax::{SyntaxKind, SyntaxSet};
    use sqruff_lib_core::lint_fix::LintFix;
    use sqruff_lib_core::linter::compute_anchor_edit_info;
    use sqruff_lib_core::parser::Parser;
    use sqruff_lib_core::parser::segments::{SegmentBuilder, Tables};

    use crate::core::config::FluffConfig;
    use crate::core::linter::core::Linter;
    use crate::core::rules::context::RuleContext;
    use crate::core::rules::crawlers::{Crawler, RootOnlyCrawler};
    use crate::core::rules::{Erased, ErasedRule, LintResult, Rule, RuleGroups, RuleSet};

    #[derive(Debug)]
    struct RuleZZ01;

    impl Rule for RuleZZ01 {
        fn load_from_config(
            &self,
            _config: &HashMap<String, sqruff_lib_core::value::Value>,
        ) -> Result<ErasedRule, String> {
            Ok(Self.erased())
        }

        fn name(&self) -> &'static str {
            "custom.always"
        }

        fn description(&self) -> &'static str {
            "Custom rule violation."
        }

        fn long_description(&self) -> &'static str {
            self.description()
        }

        fn groups(&self) -> &'static [RuleGroups] {
            &[RuleGroups::All]
        }

        fn eval(&self, context: &RuleContext) -> Vec<LintResult> {
            vec![LintResult::new(
                Some(context.segment.clone()),
                vec![],
                None,
                None,
            )]
        }

        fn crawl_behaviour(&self) -> Crawler {
            RootOnlyCrawler.into()
        }
    }

    #[test]
    fn set_ruleset_lints_with_custom_rules() {
        let config = FluffConfig::from_source("[sqruff]\nrules = ZZ01\n", None);
        let linter = Linter::new(config, None, None, false).unwrap();
        let ruleset = RuleSet::from_iter([RuleZZ01.erased()]);
        linter.set_ruleset(&ruleset).unwrap();

        let result = linter.lint_string("SELECT 1\n", None, false).unwrap();
        assert_eq!(result.violations().len(), 1);
        assert_eq!(result.violations()[0].rule_code(), "ZZ01");
        assert_eq!(result.violations()[0].description, "Custom rule violation.");
    }

    #[test]
    fn set_ruleset_preserves_initialized_rules() {
        for use_defaults in [false, true] {
            let config = FluffConfig::from_source("[sqruff]\nrules = all\n", None);
            let linter = Linter::new(config, None, None, false).unwrap();
            if !use_defaults {
                let ruleset = RuleSet::from_iter([RuleZZ01.erased()]);
                linter.set_ruleset(&ruleset).unwrap();
            }
            let original: Vec<_> = linter.rules().unwrap().iter().map(|r| r.code()).collect();

            let error = linter
                .set_ruleset(&crate::rules::get_ruleset())
                .unwrap_err();
            assert!(error.value.contains("initialized"));
            let remaining: Vec<_> = linter.rules().unwrap().iter().map(|r| r.code()).collect();
            assert_eq!(remaining, original);
        }
    }

    fn with_ruleset_project(test: impl FnOnce(&std::path::Path)) {
        struct Project(std::path::PathBuf);
        impl Drop for Project {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let project = loop {
            let suffix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("sqruff-ruleset-{}-{suffix}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => break Project(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("{error}"),
            }
        };
        test(&project.0);
    }

    #[test]
    fn installed_ruleset_survives_filename_and_path_discovery() {
        use crate::rules::capitalisation::cp01::RuleCP01;
        with_ruleset_project(|root| {
            let path = root.join("query.sql");
            std::fs::write(&path, "select  1").unwrap();
            let config = FluffConfig::from_root(None, true, None).unwrap();
            let mut linter = Linter::new(config, None, None, false).unwrap();
            linter
                .set_ruleset(&RuleSet::from_iter([RuleCP01::default().erased()]))
                .unwrap();
            for filename in [None, Some(path.to_string_lossy().into_owned())] {
                let result = linter.lint_string("select  1", filename, false).unwrap();
                assert!(
                    result.violations().is_empty(),
                    "unexpected built-in rules: {:?}",
                    result.violations()
                );
            }
            let results = linter.lint_paths(vec![path], false, &|_| false).unwrap();
            assert_eq!(results.len(), 1);
            assert!(!results.has_violations());
        });
    }

    #[test]
    fn installed_ruleset_is_reconfigured_for_each_child() {
        use crate::rules::capitalisation::cp01::RuleCP01;
        with_ruleset_project(|root| {
            std::fs::write(root.join(".sqruff"), "[sqruff]\nrules = CP01\n").unwrap();
            let custom = root.join("custom");
            let upper = root.join("upper");
            std::fs::create_dir(&custom).unwrap();
            std::fs::create_dir(&upper).unwrap();
            std::fs::write(custom.join(".sqruff"), "[sqruff]\nrules = ZZ01\n").unwrap();
            std::fs::write(
                upper.join(".sqruff"),
                "[sqruff:rules:capitalisation.keywords]\ncapitalisation_policy = upper\n",
            )
            .unwrap();
            let config = FluffConfig::from_path(root, None, false, None).unwrap();
            let mut linter = Linter::new(config, None, None, false).unwrap();
            linter
                .set_ruleset(&RuleSet::from_iter([
                    RuleZZ01.erased(),
                    RuleCP01::default().erased(),
                ]))
                .unwrap();
            assert_eq!(linter.rules().unwrap().len(), 1);
            for (dir, expected) in [(&custom, "ZZ01"), (&upper, "CP01")] {
                let path = dir.join("query.sql");
                std::fs::write(&path, "select  1").unwrap();
                let result = linter
                    .lint_string(
                        "select  1",
                        Some(path.to_string_lossy().into_owned()),
                        false,
                    )
                    .unwrap();
                assert_eq!(result.violations().len(), 1);
                assert_eq!(result.violations()[0].rule_code(), expected);
            }
            let results = linter
                .lint_paths(vec![root.to_path_buf()], false, &|_| false)
                .unwrap();
            assert_eq!(results.len(), 2);
            let mut codes = Vec::new();
            for file in results {
                assert_eq!(file.violations().len(), 1);
                codes.push(file.violations()[0].rule_code().to_string());
            }
            codes.sort();
            assert_eq!(codes, ["CP01", "ZZ01"]);
        });
    }

    #[test]
    fn installed_ruleset_is_reconfigured_for_inline_settings() {
        use crate::rules::capitalisation::cp01::RuleCP01;
        let config = FluffConfig::from_source("[sqruff]\nrules = CP01\n", None);
        let linter = Linter::new(config, None, None, false).unwrap();
        linter
            .set_ruleset(&RuleSet::from_iter([
                RuleZZ01.erased(),
                RuleCP01::default().erased(),
            ]))
            .unwrap();
        for (sql, expected) in [
            ("-- sqruff:rules:ZZ01\nselect  1", "ZZ01"),
            ("\u{feff}-- sqlfluff:rules:ZZ01\nselect  1", "ZZ01"),
            (
                "-- sqruff:rules:capitalisation.keywords:capitalisation_policy:upper\nselect  1",
                "CP01",
            ),
        ] {
            let result = linter.lint_string(sql, None, false).unwrap();
            assert_eq!(result.violations().len(), 1);
            assert_eq!(result.violations()[0].rule_code(), expected);
        }
    }

    #[test]
    fn installed_ruleset_survives_config_mutation() {
        let config = FluffConfig::from_source("[sqruff]\nrules = all\n", None);
        let mut linter = Linter::new(config, None, None, false).unwrap();
        linter
            .set_ruleset(&RuleSet::from_iter([RuleZZ01.erased()]))
            .unwrap();
        *linter.config_mut() = FluffConfig::from_source("[sqruff]\nrules = ZZ01\n", None);
        let result = linter.lint_string("SELECT 1\n", None, false).unwrap();
        assert_eq!(result.violations().len(), 1);
        assert_eq!(result.violations()[0].rule_code(), "ZZ01");
    }

    fn postgres_all_rules_linter() -> Linter {
        let config = FluffConfig::from_source(
            r#"
[sqruff]
dialect = postgres
rules = all
"#,
            None,
        );

        Linter::new(config, None, None, true).unwrap()
    }

    #[test]
    fn large_file_limit_accepts_numeric_strings_and_rejects_invalid_values() {
        use sqruff_lib_core::value::Value;

        let path = std::env::temp_dir().join(format!(
            "sqruff-large-file-limit-{}.sql",
            std::process::id()
        ));
        std::fs::write(&path, "SELECT 1\n").unwrap();
        let size = std::fs::metadata(&path).unwrap().len() as i32;
        let cases = [
            (Value::Int(0), Some(false)),
            (Value::None, Some(false)),
            (Value::Int(200), Some(false)),
            (Value::String("200".into()), Some(false)),
            (Value::String("Not a Valid value".into()), None),
            (Value::String("None".into()), None),
            (Value::Array(vec![Value::Int(1)]), None),
            (Value::Int(size), Some(false)),
            (Value::String(size.to_string().into()), Some(false)),
            (Value::Int(size - 1), Some(true)),
            (Value::Int(-1), Some(true)),
        ];
        for (value, expected) in cases {
            let mut config = FluffConfig::from_source("[sqruff]\ndialect = ansi\n", None);
            config
                .raw
                .get_mut("core")
                .unwrap()
                .as_map_mut()
                .unwrap()
                .insert("large_file_skip_byte_limit".into(), value.clone());
            let mut linter = Linter::new(config, None, None, false).unwrap();
            let result = linter.lint_paths(vec![path.clone()], false, &|_| false);
            match expected {
                Some(skip) => {
                    let result = result.unwrap();
                    assert_eq!(result.len(), usize::from(!skip), "{value:?}");
                    assert_eq!(result.files_skipped(), usize::from(skip), "{value:?}");
                }
                None => assert!(result.is_err(), "{value:?}"),
            }
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn large_file_character_limit_tracks_skipped_files() {
        let path = std::env::temp_dir().join(format!(
            "sqruff-large-file-character-limit-{}.sql",
            std::process::id()
        ));
        std::fs::write(&path, "SELECT 1\n").unwrap();
        let config = FluffConfig::from_source(
            "[sqruff]\ndialect = ansi\nlarge_file_skip_byte_limit = 0\nlarge_file_skip_char_limit = 5\n",
            None,
        );
        let mut linter = Linter::new(config, None, None, false).unwrap();
        let result = linter
            .lint_paths(vec![path.clone()], false, &|_| false)
            .unwrap();

        assert_eq!(result.len(), 0);
        assert_eq!(result.files_skipped(), 1);
        std::fs::remove_file(path).unwrap();
    }

    // test__linter__lint_string_vs_file
    // test__linter__get_violations_filter_rules
    // test__linter__linting_result__sum_dicts
    // test__linter__linting_result__combine_dicts
    // test__linter__linting_result_check_tuples_by_path
    // test__linter__linting_result_get_violations
    // test__linter__linting_parallel_thread
    // test_lint_path_parallel_wrapper_exception
    // test__linter__get_runner_processes
    // test__linter__linting_unexpected_error_handled_gracefully
    #[test]
    fn test_linter_empty_file() {
        let linter = Linter::new(
            FluffConfig::new(<_>::default(), None, None),
            None,
            None,
            false,
        )
        .unwrap();
        let tables = Tables::default();
        let parsed = linter.parse_string(&tables, "", None).unwrap();

        assert!(parsed.violations.is_empty());
    }

    #[test]
    fn max_parse_depth_rejects_deeply_nested_sql_with_an_anchor() {
        let config =
            FluffConfig::from_source("[sqruff]\ndialect = ansi\nmax_parse_depth = 100\n", None);
        let linter = Linter::new(config, None, None, true).unwrap();
        let sql = format!("SELECT {}1{}", "(".repeat(120), ")".repeat(120));
        let parsed = linter.parse_string(&Tables::default(), &sql, None).unwrap();

        let error = parsed
            .violations
            .iter()
            .find(|error| error.description.contains("Maximum parse depth exceeded"))
            .expect("expected a maximum parse depth violation");
        assert!(error.description.contains("limit 100"));
        assert!(error.line_no > 0);
        assert!(error.line_pos > 0);
    }

    #[test]
    fn default_max_parse_depth_allows_nested_tsql_function_calls() {
        // SQLFluff #7805: ordinary nested calls can exceed the old 255-depth default.
        let config = FluffConfig::from_source("[sqruff]\ndialect = tsql\n", None);
        let linter = Linter::new(config, None, None, true).unwrap();
        let sql = r#"CREATE FUNCTION [dbo].[fn_StringWithoutSpace]
(
    @string NVARCHAR(MAX)
)
RETURNS NVARCHAR(MAX)
WITH INLINE = OFF
AS
BEGIN
    RETURN (
        SELECT LTRIM(RTRIM(REPLACE(REPLACE(REPLACE(REPLACE(
            @string,
            CHAR(160), CHAR(32)),
            CHAR(32),  '()'),
            ')(',      ''),
            '()',      CHAR(32))))
    )
END
"#;
        let parsed = linter.parse_string(&Tables::default(), sql, None).unwrap();

        assert!(
            parsed
                .violations
                .iter()
                .all(|error| !error.description.contains("Maximum parse depth exceeded")),
            "unexpected parse-depth violation: {:?}",
            parsed.violations
        );

        let old_config =
            FluffConfig::from_source("[sqruff]\ndialect = tsql\nmax_parse_depth = 255\n", None);
        let old_linter = Linter::new(old_config, None, None, true).unwrap();
        let old_result = old_linter
            .parse_string(&Tables::default(), sql, None)
            .unwrap();
        assert!(
            old_result
                .violations
                .iter()
                .any(|error| error.description.contains("Maximum parse depth exceeded"))
        );
    }

    #[test]
    fn zero_max_parse_depth_disables_the_limit() {
        let config =
            FluffConfig::from_source("[sqruff]\ndialect = ansi\nmax_parse_depth = 0\n", None);
        let parser: Parser = (&config).into();

        assert_eq!(parser.max_parse_depth(), 0);
    }

    #[test]
    fn max_parse_nodes_rejects_wide_sql_with_an_anchor() {
        let config =
            FluffConfig::from_source("[sqruff]\ndialect = ansi\nmax_parse_nodes = 300\n", None);
        let linter = Linter::new(config, None, None, true).unwrap();
        let expr = "x=x=x=x=x=x=x";
        let sql = format!("SELECT {}", vec![expr; 80].join(","));
        let parsed = linter.parse_string(&Tables::default(), &sql, None).unwrap();

        let error = parsed
            .violations
            .iter()
            .find(|error| {
                error
                    .description
                    .contains("Maximum parse node count exceeded")
            })
            .expect("expected a maximum parse node violation");
        assert!(error.description.contains("limit 300"));
        assert!(error.line_no > 0);
        assert!(error.line_pos > 0);
    }

    #[test]
    fn max_parse_nodes_counts_tree_nodes_beyond_tokens() {
        let config =
            FluffConfig::from_source("[sqruff]\ndialect = ansi\nmax_parse_nodes = 6\n", None);
        let linter = Linter::new(config, None, None, true).unwrap();
        let parsed = linter
            .parse_string(&Tables::default(), "SELECT 1", None)
            .unwrap();
        assert!(parsed.violations.iter().any(|error| {
            error
                .description
                .contains("Maximum parse node count exceeded")
        }));
    }

    #[test]
    fn zero_max_parse_nodes_disables_the_limit() {
        let config =
            FluffConfig::from_source("[sqruff]\ndialect = ansi\nmax_parse_nodes = 0\n", None);
        let parser: Parser = (&config).into();
        assert_eq!(parser.max_parse_nodes(), 0);
        let linter = Linter::new(config, None, None, true).unwrap();
        let parsed = linter
            .parse_string(&Tables::default(), "SELECT 1", None)
            .unwrap();
        assert!(!parsed.violations.iter().any(|error| {
            error
                .description
                .contains("Maximum parse node count exceeded")
        }));
    }

    #[test]
    fn test_structural_fix_that_breaks_parsing_is_invalid() {
        let config = FluffConfig::new(<_>::default(), None, None);
        let linter = Linter::new(config, None, None, false).unwrap();
        let tables = Tables::default();
        let tree = linter
            .parse_string(&tables, "SELECT 1 FROM a", None)
            .unwrap()
            .tree
            .unwrap();
        let numeric = tree
            .recursive_crawl(
                &SyntaxSet::single(SyntaxKind::NumericLiteral),
                true,
                &SyntaxSet::EMPTY,
                true,
            )
            .into_iter()
            .next()
            .unwrap();
        let replacement = vec![
            SegmentBuilder::token(tables.next_id(), "1", SyntaxKind::NumericLiteral).finish(),
            SegmentBuilder::whitespace(tables.next_id(), " "),
            SegmentBuilder::token(tables.next_id(), "1", SyntaxKind::NumericLiteral).finish(),
            SegmentBuilder::whitespace(tables.next_id(), " "),
            SegmentBuilder::token(tables.next_id(), "1", SyntaxKind::NumericLiteral).finish(),
        ];
        let mut fixes = HashMap::new();
        compute_anchor_edit_info(
            &mut fixes,
            vec![LintFix::replace(numeric, replacement, None)],
        );
        let parser: Parser = linter.config().into();
        let mut parse_context = (&parser).into();

        let (_, _, _, valid) = tree.apply_fixes(&mut fixes, &mut parse_context);

        assert!(!valid);
    }

    #[test]
    fn test_apply_fixes_respects_fix_even_unparsable() {
        const SQL: &str = "SELECT\n    a as b,\n    42,\n    `multiple_x` as c\nfrom cte\n";

        let apply_inside_unparsable = |fix_even_unparsable| {
            let config = FluffConfig::from_source(
                r#"
[sqruff]
dialect = ansi
"#,
                None,
            );
            let linter = Linter::new(config, None, None, true).unwrap();
            let tables = Tables::default();
            let tree = linter
                .parse_string(&tables, SQL, None)
                .unwrap()
                .tree
                .unwrap();
            let unparsable = tree
                .recursive_crawl(
                    &SyntaxSet::single(SyntaxKind::Unparsable),
                    true,
                    &SyntaxSet::EMPTY,
                    true,
                )
                .into_iter()
                .next()
                .unwrap();
            let target = unparsable
                .get_raw_segments()
                .into_iter()
                .find(|segment| segment.is_code())
                .unwrap();
            let replacement = SegmentBuilder::token(
                tables.next_id(),
                "fixed_unparsable_token",
                target.get_type(),
            )
            .finish();
            let mut fixes = HashMap::new();
            compute_anchor_edit_info(
                &mut fixes,
                vec![LintFix::replace(target, vec![replacement], None)],
            );
            let parser: Parser = linter.config().into();
            let mut parse_context = (&parser).into();
            let (fixed, _, _, valid) =
                tree.apply_fixes_with_options(&mut fixes, &mut parse_context, fix_even_unparsable);

            assert!(valid);
            fixed.raw().to_string()
        };

        assert_eq!(apply_inside_unparsable(false), SQL);
        assert!(apply_inside_unparsable(true).contains("fixed_unparsable_token"));
    }

    // test__linter__mask_templated_violations
    // test__linter__encoding
    // test_delayed_exception
    // test__attempt_to_change_templater_warning

    #[test]
    #[ignore = "The implementation of Lexer::lex_templated_file is required"]
    fn test_advanced_api_methods() {
        let sql = "
        WITH cte AS (
            SELECT * FROM tab_a
        )
        SELECT
            cte.col_a,
            tab_b.col_b
        FROM cte
        INNER JOIN tab_b;
        "
        .to_string();

        let linter = Linter::new(
            FluffConfig::new(<_>::default(), None, None),
            None,
            None,
            false,
        )
        .unwrap();
        let tables = Tables::default();
        let _parsed = linter.parse_string(&tables, &sql, None).unwrap();
    }

    #[test]
    fn test_normalise_newlines() {
        let in_str = "SELECT\r\n foo\n FROM \r \n\r bar;";
        let out_str = "SELECT\n foo\n FROM \n \n\n bar;";

        assert_eq!(Linter::normalise_newlines(in_str).0, out_str);
    }

    /// Regression test for https://github.com/quarylabs/sqruff/issues/2354
    /// When a templater fails (e.g., dbt/jinja can't find a project), the
    /// fallback should not produce false positive LT01 violations on template
    /// syntax like `{{ ref('stg_users') }}`.
    #[test]
    fn test_templater_error_skips_linting() {
        use crate::core::linter::common::{NewlineMap, RenderedFile};
        use sqruff_lib_core::errors::SQLTemplaterError;
        use sqruff_lib_core::templaters::TemplatedFile;

        let source =
            "SELECT *\nFROM {{ ref('stg_users') }}\nWHERE created_at > '{{ var(\"start_date\") }}'";
        let linter = Linter::new(
            FluffConfig::new(<_>::default(), None, None),
            None,
            None,
            false,
        )
        .unwrap();

        // Simulate a failed templater by creating a RenderedFile with
        // templater_violations (this is what render_files_batch does when
        // the dbt/jinja templater fails).
        let rendered = RenderedFile {
            templated_file: TemplatedFile::new(
                source.to_string(),
                "test.sql".to_string(),
                None,
                None,
                None,
            )
            .unwrap(),
            alternate_templated_files: Vec::new(),
            templater_violations: vec![SQLTemplaterError::new(
                "Failed to template file: dbt project not found".to_string(),
            )],
            filename: "test.sql".to_string(),
            source_str: source.to_string(),
            newline_map: NewlineMap::default(),
        };

        let result = linter.lint_rendered(rendered, false).unwrap();
        let violations = result.violations();

        // Should have exactly 1 violation: the templater error.
        // Should NOT have any LT01 spacing violations.
        assert_eq!(violations.len(), 1);
        assert!(violations[0].desc().contains("Failed to template file"));
        assert!(
            !violations.iter().any(|v| v.rule_code() == "LT01"),
            "Should not have LT01 false positives on template syntax"
        );
    }

    #[test]
    fn test_postgres_case_else_concat_does_not_raise_lt01_and_fixes_cleanly() {
        let sql = r#"select case
      when a = 1 then 'one'
      when a = 2 then 'two'
  else 'other' || 's'
    end as b
from test;
"#;
        let expected = r#"select
    case
        when a = 1 then 'one'
        when a = 2 then 'two'
        else 'other' || 's'
    end as b
from test;
"#;

        let mut linter = postgres_all_rules_linter();
        let linted = linter.lint_string_wrapped(sql, false).unwrap();
        let violations = linted.violations();

        assert!(
            !violations.iter().any(|v| v.rule_code() == "LT01"),
            "Expected no LT01 violations, got: {:?}",
            violations
                .iter()
                .map(|v| (v.rule_code(), v.desc().to_string()))
                .collect::<Vec<_>>()
        );
        assert!(
            violations.iter().all(|v| v.rule_code() == "LT02"),
            "Expected only LT02 violations, got: {:?}",
            violations
                .iter()
                .map(|v| (v.rule_code(), v.desc().to_string()))
                .collect::<Vec<_>>()
        );

        let fixed = postgres_all_rules_linter()
            .lint_string_wrapped(sql, true)
            .unwrap()
            .fix_string();

        assert_eq!(fixed, expected);
    }

    #[test]
    fn test_postgres_case_else_binary_operator_spacing_still_triggers_lt01() {
        let sql = r#"select case
      when a = 1 then 'one'
  else 1+2
    end as b
from test;
"#;
        let expected = r#"select
    case
        when a = 1 then 'one'
        else 1 + 2
    end as b
from test;
"#;

        let mut linter = postgres_all_rules_linter();
        let linted = linter.lint_string_wrapped(sql, false).unwrap();
        let violations = linted.violations();

        assert!(
            violations.iter().any(|v| v.rule_code() == "LT01"),
            "Expected LT01 violations, got: {:?}",
            violations
                .iter()
                .map(|v| (v.rule_code(), v.desc().to_string()))
                .collect::<Vec<_>>()
        );

        let fixed = postgres_all_rules_linter()
            .lint_string_wrapped(sql, true)
            .unwrap()
            .fix_string();

        assert_eq!(fixed, expected);
    }

    fn postgres_linter_with_rules(rules: &str) -> Linter {
        let config = FluffConfig::from_source(
            &format!("[sqruff]\ndialect = postgres\nrules = {rules}\n"),
            None,
        );
        Linter::new(config, None, None, true).unwrap()
    }

    fn source_patch_summary(
        sql: &str,
        rules: &str,
    ) -> (Vec<(std::ops::Range<usize>, String)>, String) {
        let linted = postgres_linter_with_rules(rules)
            .lint_string_wrapped(sql, true)
            .unwrap();
        let patches = linted
            .source_patches()
            .into_iter()
            .map(|patch| (patch.source_slice, patch.fixed_raw.to_string()))
            .collect();
        (patches, linted.fix_string())
    }

    /// Apply `source_patches()` to the original input, like an external
    /// consumer would.
    fn apply_source_patches(source: &str, patches: &[(std::ops::Range<usize>, String)]) -> String {
        let mut fixed = String::new();
        let mut idx = 0;
        for (range, replacement) in patches {
            fixed.push_str(&source[idx..range.start]);
            fixed.push_str(replacement);
            idx = range.end;
        }
        fixed.push_str(&source[idx..]);
        fixed
    }

    #[test]
    fn test_source_patches_are_granular_for_literal_files() {
        let sql = "DELETE FROM jobs where id = $1";
        let (patches, fixed) = source_patch_summary(sql, "CP01");

        assert_eq!(patches, vec![(17..22, "WHERE".to_string())]);
        assert_eq!(fixed, "DELETE FROM jobs WHERE id = $1");
        assert_eq!(apply_source_patches(sql, &patches), fixed);
    }

    #[test]
    fn test_source_patches_cover_deletion_alongside_insertion() {
        let sql = "select a,b   from   t where x=1 and y  = 2";
        let (patches, fixed) = source_patch_summary(sql, "LT01");

        assert_eq!(
            patches,
            vec![
                (9..9, " ".to_string()),
                (10..13, " ".to_string()),
                (17..20, " ".to_string()),
                (29..29, " ".to_string()),
                (30..30, " ".to_string()),
                (37..39, " ".to_string()),
            ]
        );
        assert_eq!(fixed, "select a, b from t where x = 1 and y = 2");
        assert_eq!(apply_source_patches(sql, &patches), fixed);
    }

    #[test]
    fn test_source_patches_keep_multiple_insertions_at_same_point() {
        let sql = "select\n    a AND\n    -- comment1!\n    b\nfrom foo\n";
        let (patches, fixed) = source_patch_summary(sql, "LT03");

        assert_eq!(
            patches,
            vec![
                (12..16, String::new()),
                (38..38, "AND".to_string()),
                (38..38, " ".to_string()),
            ]
        );
        assert_eq!(
            fixed,
            "select\n    a\n    -- comment1!\n    AND b\nfrom foo\n"
        );
        assert_eq!(apply_source_patches(sql, &patches), fixed);
    }

    #[test]
    fn test_source_patches_use_original_crlf_byte_offsets() {
        let sql = "SELECT 1\r\nwhere id = $1";
        let (patches, fixed) = source_patch_summary(sql, "CP01");

        assert_eq!(patches, vec![(10..15, "WHERE".to_string())]);
        assert_eq!(
            apply_source_patches(sql, &patches),
            "SELECT 1\r\nWHERE id = $1"
        );
        // `fix_string()` still works on the normalised source.
        assert_eq!(fixed, "SELECT 1\nWHERE id = $1");
    }

    #[test]
    fn test_source_patches_apply_to_crlf_input_when_edits_touch_newlines() {
        // The trailing whitespace deletions run into the `\r\n`, and the later
        // patches sit behind several collapsed newlines.
        let sql = "select a  \r\n  from   t  \r\nwhere x=1\r\n";
        let (patches, fixed) = source_patch_summary(sql, "LT01");

        assert_eq!(
            apply_source_patches(sql, &patches),
            "select a\r\n  from t\r\nwhere x = 1\r\n"
        );
        assert_eq!(fixed, "select a\n  from t\nwhere x = 1\n");
    }
}
