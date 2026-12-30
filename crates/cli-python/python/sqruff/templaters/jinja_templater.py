"""Defines the templaters."""

import codecs
import copy
import importlib
import logging
import os.path
import pkgutil
import re
import sys
from collections.abc import Mapping
from functools import reduce
from types import CodeType
from typing import (
    Any,
    Callable,
    Dict,
    Iterable,
    Iterator,
    List,
    Optional,
    Set,
    Tuple,
    Type,
    Union,
    cast,
)

import jinja2.nodes
import jinja2.parser
from charset_normalizer import from_bytes
from jinja2 import (
    Environment,
    FileSystemLoader,
    TemplateError,
    TemplateSyntaxError,
    meta,
)
from jinja2.defaults import DEFAULT_POLICIES
from jinja2.exceptions import TemplateNotFound, UndefinedError
from jinja2.ext import ExprStmtExtension, Extension
from jinja2.filters import FILTERS as DEFAULT_FILTERS
from jinja2.sandbox import SandboxedEnvironment
from jinja2.tests import TESTS as DEFAULT_TESTS

from sqruff.templaters.jinja_templater_builtins_dbt import (
    DBT_BUILTINS,
    DbtMacroWrapper,
    DbtSandboxedEnvironment,
)
from sqruff.templaters.jinja_templater_tracers import JinjaAnalyzer, JinjaTrace
from sqruff.templaters.python_templater import (
    FluffConfig,
    PythonTemplater,
    RawFileSlice,
    SQLTemplaterError,
    TemplatedFile,
    TemplatedFileSlice,
    fluff_config_from_json,
    slice_length,
)

# Instantiate the templater logger
templater_logger = logging.getLogger("sqlfluff.templater")

# Compiled macro code, shared by environments that compile the same text the
# same way. Rendering a file loads each macro file two or more times (see
# `_get_env_context`), so this saves compiling the same macros over and over.
_MACRO_CODE_CACHE: dict[tuple[Any, ...], CodeType] = {}
# The cache is cleared at this size, so a long-running process whose macro
# files keep changing does not grow it without limit.
_MACRO_CODE_CACHE_MAX_SIZE = 1024
# Jinja's defaults as they were when this module was imported, so that later
# changes to them, in place or not, stop code from being reused.
_JINJA_FILTERS = dict(DEFAULT_FILTERS)
_JINJA_TESTS = dict(DEFAULT_TESTS)
_JINJA_POLICIES = copy.deepcopy(DEFAULT_POLICIES)
# The attributes that Jinja's own environments set on themselves. Anything else
# on an environment, such as a code generator set on the instance, could change
# how it compiles.
_JINJA_ENV_ATTRIBUTES = frozenset(vars(SandboxedEnvironment()))


def _holds_same_objects(mapping: Mapping[str, Any], default: Mapping[str, Any]) -> bool:
    """Return whether ``mapping`` has the same keys and objects as ``default``."""
    return mapping.keys() == default.keys() and all(
        mapping[key] is value for key, value in default.items()
    )


def _compile_macro_template(template: str, env: Environment) -> CodeType:
    """Compile a macro template, reusing code compiled earlier in this process.

    While compiling, Jinja can run filters, tests, ``finalize``, ``autoescape``,
    the ``undefined`` class, extensions and environment methods, for example to
    fold constants, and its filters can read the environment's policies. Code is
    only reused when all of these are Jinja's defaults, as they were when this
    module was imported, or sqruff's own, and nothing else is set on the
    environment. Then compiling again would run no other code and give the same
    result. The template text, environment class, extensions and settings must
    also match.

    Raises:
        TemplateSyntaxError: If the template is invalid. Failures are not
            cached, so an invalid template raises every time.
    """
    extension_types = tuple(type(ext) for ext in env.iter_extensions())
    if not (
        # A nested config section under `macros` is not a string. Leave it to
        # Jinja, which raises its own error for it.
        isinstance(template, str)
        and type(env) in (Environment, SandboxedEnvironment, DbtSandboxedEnvironment)
        and vars(env).keys() <= _JINJA_ENV_ATTRIBUTES
        and all(
            t in (ExprStmtExtension, DBTTestExtension, DBTMaterializationExtension)
            for t in extension_types
        )
        and _holds_same_objects(env.filters, _JINJA_FILTERS)
        and _holds_same_objects(env.tests, _JINJA_TESTS)
        and env.policies == _JINJA_POLICIES
        and env.finalize is None
        and isinstance(env.autoescape, bool)
        and env.undefined is jinja2.Undefined
    ):
        return env.compile(template)
    key = (
        template,
        type(env),
        extension_types,
        # The lexer settings, as in `jinja2.lexer.get_lexer`.
        env.block_start_string,
        env.block_end_string,
        env.variable_start_string,
        env.variable_end_string,
        env.comment_start_string,
        env.comment_end_string,
        env.line_statement_prefix,
        env.line_comment_prefix,
        env.trim_blocks,
        env.lstrip_blocks,
        env.newline_sequence,
        env.keep_trailing_newline,
        env.optimized,
        env.is_async,
        env.autoescape,
    )
    code = _MACRO_CODE_CACHE.get(key)
    if code is None:
        code = env.compile(template)
        if len(_MACRO_CODE_CACHE) >= _MACRO_CODE_CACHE_MAX_SIZE:
            _MACRO_CODE_CACHE.clear()
        _MACRO_CODE_CACHE[key] = code
    return code


def is_zero_slice(s: slice) -> bool:
    """Return true if this is a zero slice."""
    is_zero: bool = s.stop == s.start
    return is_zero


class UndefinedRecorder:
    """Similar to jinja2.StrictUndefined, but remembers, not fails."""

    # Tell Jinja this object is safe to call and does not alter data.
    # https://jinja.palletsprojects.com/en/3.0.x/sandbox/#jinja2.sandbox.SandboxedEnvironment.is_safe_callable
    unsafe_callable = False
    alters_data = False

    def __init__(self, name: str, undefined_set: Set[str]) -> None:
        self.name = name
        # Reference to undefined set to modify, it is assumed that the
        # calling code keeps a reference to this variable to they can
        # continue to access it after modification by this class.
        self.undefined_set = undefined_set

    def __str__(self) -> str:
        """Treat undefined vars as empty, but remember for later."""
        self.undefined_set.add(self.name)
        return ""

    def __getattr__(self, item: str) -> "UndefinedRecorder":
        """Don't fail when called, remember instead."""
        self.undefined_set.add(self.name)
        return UndefinedRecorder(f"{self.name}.{item}", self.undefined_set)

    def __getitem__(self, item: str) -> "UndefinedRecorder":
        """Don't fail when called, remember instead."""
        self.undefined_set.add(self.name)
        return UndefinedRecorder(f"{self.name}.{item}", self.undefined_set)

    def __call__(self, *args: Any, **kwargs: Any) -> "UndefinedRecorder":
        """Don't fail when called unlike parent class."""
        return UndefinedRecorder(f"{self.name}()", self.undefined_set)

    def __iter__(self) -> Iterator["UndefinedRecorder"]:
        """Don't fail when iterated, remember instead."""
        self.undefined_set.add(self.name)
        yield UndefinedRecorder(f"iter({self.name})", self.undefined_set)


class JinjaTemplater(PythonTemplater):
    """A templater using the jinja2 library.

    See: https://jinja.palletsprojects.com/
    """

    class Libraries:
        """Mock namespace for user-defined Jinja library."""

    @staticmethod
    def _extract_macros_from_template(
        template: str, env: Environment, ctx: Dict[str, Any]
    ) -> Dict[str, DbtMacroWrapper]:
        """Take a template string and extract any macros from it.

        Lovingly inspired by http://codyaray.com/2015/05/auto-load-jinja2-macros

        Raises:
            TemplateSyntaxError: If the macro we try to load has invalid
                syntax. We assume that outer functions will catch this
                exception and handle it appropriately.

        """
        from jinja2.runtime import Macro

        # Iterate through keys exported from the loaded template string
        context: Dict[str, DbtMacroWrapper] = {}
        macro_template = env.template_class.from_code(
            env, _compile_macro_template(template, env), env.make_globals(ctx)
        )

        # This is kind of low level and hacky but it works
        try:
            for k in macro_template.module.__dict__:
                attr = getattr(macro_template.module, k)
                # Is it a macro? If so install it at the name of the macro
                if isinstance(attr, Macro):
                    context[k] = DbtMacroWrapper(attr)
        except UndefinedError:
            # This occurs if any file in the macro path references an
            # undefined Jinja variable. It's safe to ignore this. Any
            # meaningful issues will surface later at linting time.
            pass
        # Return the context
        return context

    @classmethod
    def _extract_macros_from_path(
        cls,
        path: List[str],
        env: Environment,
        ctx: Dict[str, Any],
        exclude_paths: Optional[List[str]] = None,
        config_encoding: str = "autodetect",
    ) -> Dict[str, DbtMacroWrapper]:
        """Take a path and extract macros from it.

        Args:
            path (List[str]): A list of paths.
            env (Environment): The environment object.
            ctx (Dict): The context dictionary.
            exclude_paths (Optional[[List][str]]): A list of paths to exclude
            config_encoding: The configured encoding or autodetect.

        Returns:
            dict: A dictionary containing the extracted macros.

        Raises:
            ValueError: If a path does not exist.
            SQLTemplaterError: If there is an error in the Jinja macro file.

        """
        macro_ctx: Dict[str, DbtMacroWrapper] = {}
        for path_entry in path:
            # Does it exist? It should as this check was done on config load.
            if not os.path.exists(path_entry):
                raise ValueError(f"Path does not exist: {path_entry}")

            if os.path.isfile(path_entry):
                if exclude_paths:
                    if cls._exclude_macros(
                        macro_path=path_entry, exclude_macros_path=exclude_paths
                    ):
                        continue
                # It's a file. Extract macros from it.
                if config_encoding == "autodetect":
                    with open(path_entry, "rb") as binary_file:
                        data = binary_file.read()
                    if data.startswith((codecs.BOM_UTF32_BE, codecs.BOM_UTF32_LE)):
                        encoding = "utf-32"
                    elif data.startswith((codecs.BOM_UTF16_BE, codecs.BOM_UTF16_LE)):
                        encoding = "utf-16"
                    elif data.startswith(codecs.BOM_UTF8):
                        encoding = "utf-8-sig"
                    elif data.isascii():
                        encoding = "ascii"
                    else:
                        detected = from_bytes(data).best()
                        encoding = (
                            detected.encoding if detected is not None else "utf-8"
                        )
                else:
                    encoding = config_encoding
                with open(path_entry, encoding=encoding) as opened_file:
                    template = opened_file.read()
                # Update the context with macros from the file.
                try:
                    macro_ctx.update(
                        cls._extract_macros_from_template(template, env=env, ctx=ctx)
                    )
                except TemplateSyntaxError as err:
                    raise SQLTemplaterError(
                        f"Error in Jinja macro file {os.path.relpath(path_entry)}: "
                        f"{err.message}",
                        line_no=err.lineno,
                        line_pos=1,
                    ) from err
            else:
                # It's a directory. Iterate through files in it and extract from them.
                for dirpath, _, files in os.walk(path_entry):
                    for fname in files:
                        if fname.endswith(".sql"):
                            macro_ctx.update(
                                cls._extract_macros_from_path(
                                    [os.path.join(dirpath, fname)],
                                    env=env,
                                    ctx=ctx,
                                    exclude_paths=exclude_paths,
                                    config_encoding=config_encoding,
                                )
                            )
        return macro_ctx

    def _extract_macros(
        self, config: FluffConfig, env: Environment, ctx: Dict[str, Any]
    ) -> Dict[str, DbtMacroWrapper]:
        """Load macros from ``load_macros_from_path``."""
        macro_ctx: Dict[str, DbtMacroWrapper] = {}

        macros_path = self._get_macros_path(config, "load_macros_from_path")
        exclude_macros_path = self._get_macros_path(config, "exclude_macros_from_path")
        if macros_path:
            macro_ctx.update(
                self._extract_macros_from_path(
                    macros_path,
                    env=env,
                    ctx=ctx,
                    exclude_paths=exclude_macros_path,
                    config_encoding=config.encoding,
                )
            )

        return macro_ctx

    # TODO Potentially reimplement
    # def _extract_macros_from_config(
    #     self, config: FluffConfig, env: Environment, ctx: Dict[str, Any]
    # ) -> Dict[str, "Macro"]:
    #     """Take a config and load any macros from it.
    #
    #     Args:
    #         config: The config to extract macros from.
    #         env: The environment.
    #         ctx: The context.
    #
    #     Returns:
    #         dict: A dictionary containing the extracted macros.
    #     """
    #     if config:
    #         loaded_context = (
    #             config.get_section((self.templater_selector, self.name, "macros")) or {}
    #         )
    #     else:  # pragma: no cover TODO?
    #         loaded_context = {}
    #
    #     # Iterate to load macros
    #     macro_ctx: Dict[str, "Macro"] = {}
    #     for value in loaded_context.values():
    #         try:
    #             macro_ctx.update(
    #                 self._extract_macros_from_template(value, env=env, ctx=ctx)
    #             )
    #         except TemplateSyntaxError as err:
    #             raise SQLFluffUserError(
    #                 f"Error loading user provided macro:\n`{value}`\n> {err}."
    #             )
    #     return macro_ctx

    def _extract_libraries_from_config(self, config: FluffConfig) -> Dict[str, Any]:
        """Extracts libraries from the given configuration.

        This function iterates over the modules in the library path and
        imports them dynamically. The imported modules are then added to a 'Libraries'
        object, which is returned as a dictionary excluding magic methods.

        Args:
            config: The configuration object.

        Returns:
            dict: A dictionary containing the extracted libraries.

        """
        # If a more global library_path is set, let that take precedence.
        library_paths = config.jinja_library_paths
        if not library_paths:
            return {}

        extracted_libraries: Dict[str, Any] = {}
        for library_path in library_paths:
            libraries = JinjaTemplater.Libraries()

            # If library_path has __init__.py we parse it as one module, else we parse
            # it as a set of modules.
            is_library_module = os.path.exists(
                os.path.join(library_path, "__init__.py")
            )
            library_module_name = os.path.basename(library_path)

            # Need to go one level up to parse as a module correctly
            walk_path = (
                os.path.join(library_path, "..") if is_library_module else library_path
            )

            for module_finder, module_name, _ in pkgutil.walk_packages([walk_path]):
                # skip other modules that can be near module_dir
                if is_library_module and not module_name.startswith(
                    library_module_name
                ):
                    continue

                # import_module is deprecated as of python 3.4. This follows roughly
                # the guidance of the python docs:
                # https://docs.python.org/3/library/importlib.html#approximating-importlib-import-module
                spec = module_finder.find_spec(module_name, None)
                assert spec, (
                    f"Module {module_name} failed to be found despite being listed."
                )
                module = importlib.util.module_from_spec(spec)
                sys.modules[module_name] = module
                assert spec.loader, f"Module {module_name} missing expected loader."
                spec.loader.exec_module(module)

                if "." in module_name:  # nested modules have `.` in module_name
                    *module_path, last_module_name = module_name.split(".")
                    # find parent module recursively
                    parent_module = reduce(
                        lambda res, path_part: getattr(res, path_part),
                        module_path,
                        libraries,
                    )

                    # set attribute on module object to make jinja working correctly
                    setattr(parent_module, last_module_name, module)
                else:
                    # set attr on `libraries` obj to make it work in jinja nicely
                    setattr(libraries, module_name, module)

            if is_library_module:
                # when library is module we have one more root module in hierarchy and
                # we remove it
                libraries = getattr(libraries, library_module_name)

            # remove magic methods from result
            extracted_libraries.update(
                {
                    key: value
                    for key, value in libraries.__dict__.items()
                    if not key.startswith("__")
                }
            )

        return extracted_libraries

    @classmethod
    def _crawl_tree(
        cls, tree: jinja2.nodes.Node, variable_names: Set[str], raw: str
    ) -> Iterator[SQLTemplaterError]:
        """Crawl the tree looking for occurrences of the undeclared values."""
        # First iterate through children
        for elem in tree.iter_child_nodes():
            yield from cls._crawl_tree(elem, variable_names, raw)
        # Then assess self
        if isinstance(tree, jinja2.nodes.Name) and tree.name in variable_names:
            line_no: int = tree.lineno
            tree_name: str = tree.name
            line = raw.split("\n")[line_no - 1]
            pos = line.index(tree_name) + 1
            yield SQLTemplaterError(
                f"Undefined jinja template variable: {tree_name!r}",
                line_no=line_no,
                line_pos=pos,
            )

    def _get_jinja_env_kwargs(self, config: Optional[FluffConfig]) -> Dict[str, str]:
        """Read optional Jinja delimiter overrides from config.

        Returns a dict of kwargs to splat into SandboxedEnvironment.
        All keys are optional; absent keys fall back to Jinja defaults
        (``{{ }}`` for variables, ``{% %}`` for blocks, ``{# #}`` for
        comments).
        """
        kwargs: Dict[str, str] = {}
        if not config:
            return kwargs
        for key in (
            "variable_start_string",
            "variable_end_string",
            "block_start_string",
            "block_end_string",
            "comment_start_string",
            "comment_end_string",
        ):
            val = getattr(config, f"jinja_{key}", None)
            if val is not None:
                kwargs[key] = val
        return kwargs

    def _get_jinja_env(self, config: Optional[FluffConfig] = None) -> Environment:
        """Get a properly configured jinja environment.

        This method returns a properly configured jinja environment. It
        first checks if the 'ignore' key is present in the config dictionary and
        if it contains the value 'templating'. If so, it creates a subclass of
        FileSystemLoader called SafeFileSystemLoader that overrides the
        get_source method to handle missing templates when templating is ignored.
        If 'ignore' is not present or does not contain 'templating', it uses the
        regular FileSystemLoader. It then sets the extensions to ['jinja2.ext.do']
        and adds the dbt test and materialization extensions if _apply_dbt_builtins returns
        True. Finally, it returns a SandboxedEnvironment object with the
        specified settings.

        Args:
            config (dict, optional): A dictionary containing configuration settings.

        Returns:
            jinja2.Environment: A properly configured jinja environment.

        """
        loader: Optional[FileSystemLoader]
        macros_path = self._get_macros_path(config, "load_macros_from_path")
        loader_search_path = self._get_loader_search_path(config)
        final_search_path = (loader_search_path or []) + (macros_path or [])

        # Retain the Jinja-specific option as an alias for core ignore=templating.
        ignore_templating = config and (
            config.ignore_templating or config.jinja_ignore_templating
        )
        if ignore_templating:

            class SafeFileSystemLoader(FileSystemLoader):
                def get_source(
                    self, environment: Environment, name: str
                ) -> Tuple[str, str, Callable[..., Any]]:
                    try:
                        if not isinstance(name, DummyUndefined):
                            return super().get_source(environment, name)
                        raise TemplateNotFound(str(name))
                    except TemplateNotFound:
                        # When ignore=templating is set, treat missing files
                        # or attempts to load an "Undefined" file as the first
                        # 'base' part of the name / filename rather than failing.
                        templater_logger.debug(
                            "Providing dummy contents for Jinja macro file: %s", name
                        )
                        value = os.path.splitext(os.path.basename(str(name)))[0]
                        return value, f"{value}.sql", lambda: False

            loader = SafeFileSystemLoader(final_search_path or [])
        else:
            loader = FileSystemLoader(final_search_path) if final_search_path else None
        extensions: List[Union[str, Type[Extension]]] = ["jinja2.ext.do"]
        environment_class = SandboxedEnvironment
        if self._apply_dbt_builtins(config):
            extensions.extend([DBTTestExtension, DBTMaterializationExtension])
            environment_class = DbtSandboxedEnvironment

        return environment_class(
            # We explicitly want to preserve newlines.
            keep_trailing_newline=True,
            # The do extension allows the "do" directive
            autoescape=False,
            extensions=extensions,
            loader=loader,
            **self._get_jinja_env_kwargs(config),
        )

    def _get_macros_path(
        self, config: Optional[FluffConfig], key: str
    ) -> Optional[List[str]]:
        """Get the list of macros paths from the provided config object.

        This method searches for a config section specified by the
        templater_selector, name, and key specified. If the section is
        found, it retrieves the value associated with that section and splits it into
        a list of strings using a comma as the delimiter. The resulting list is
        stripped of whitespace and empty strings and returned. If the section is not
        found or the resulting list is empty, it returns None.

        Args:
            config (FluffConfig): The config object to search for the macros path
                section.
            key (str): Key to load the macros path from the config file.
                Also used for loading the excluding macros path from config.

        Returns:
            Optional[List[str]]: The list of macros paths if found, None otherwise.

        """
        if config:
            if key == "load_macros_from_path":
                macros_path = config.jinja_templater_paths
            elif key == "exclude_macros_from_path":
                macros_path = config.jinja_exclude_macros_from_path
            else:
                return None
            if macros_path:
                return macros_path
        return None

    def _get_loader_search_path(
        self, config: Optional[FluffConfig]
    ) -> Optional[List[str]]:
        """Get the list of Jinja loader search paths from the provided config object.

        This method searches for a config section specified by the
        templater_selector, name, and 'loader_search_path' keys. If the section is
        found, it retrieves the value associated with that section and splits it into
        a list of strings using a comma as the delimiter. The resulting list is
        stripped of whitespace and empty strings and returned. If the section is not
        found or the resulting list is empty, it returns None.

        Args:
            config (FluffConfig): The config object to search for the loader search
                path section.

        Returns:
            Optional[List[str]]: The list of loader search paths if found, None
                otherwise.

        """
        if config:
            loader_search_path = config.jinja_loader_search_path
            if loader_search_path:
                return loader_search_path
        return None

    def _get_jinja_analyzer(
        self,
        raw_str: str,
        env: Environment,
        config: Optional[FluffConfig] = None,
    ) -> JinjaAnalyzer:
        """Creates a new object derived from JinjaAnalyzer.

        Derived classes can provide their own analyzers (e.g. to support custom Jinja
        tags).
        """
        return JinjaAnalyzer(raw_str, env)

    def _apply_dbt_builtins(self, config: Optional[FluffConfig]) -> bool:
        """Check if dbt builtins should be applied from the provided config object.

        This method searches for a config section specified by the
        templater_selector, name, and 'apply_dbt_builtins' keys. If the section
        is found, it returns the value associated with that section. If the
        section is not found, it returns False.

        Args:
            config (FluffConfig): The config object to search for the apply_dbt_builtins
                section.

        Returns:
            bool: True if dbt builtins should be applied, False otherwise.

        """
        if config:
            return config.jinja_apply_dbt_builtins
        return False

    def _get_env_context(
        self,
        fname: Optional[str],
        config: Optional[FluffConfig],
        context: Optional[Dict[str, Any]],
        env: Environment,
    ) -> Dict[str, Any]:
        """Get the templating context from the config.

        NOTE: This closely mirrors the `get_context` method which we inherit from the
        python templater, but extends the signature. For that reason we define a new
        method here, which internally refers to `get_context`.

        Args:
            fname (str, optional): The name of the file.
            config (dict, optional): The configuration.
            env: The Jinja Environment.

        Returns:
            dict: The templating context.

        """
        # Load the context
        live_context = self.get_context(fname, config, context)
        # Apply dbt builtin functions if we're allowed.
        if config:
            # first make libraries available in the context
            # so they can be used by the macros too
            libraries = self._extract_libraries_from_config(config=config)
            live_context.update(libraries)

            jinja_filters = libraries.get("SQLFLUFF_JINJA_FILTERS")
            if jinja_filters:
                env.filters.update(jinja_filters)

            if self._apply_dbt_builtins(config):
                for name in DBT_BUILTINS:
                    # Only apply if it hasn't already been set at this stage.
                    if name not in live_context:
                        live_context[name] = DBT_BUILTINS[name]

        # Load macros from path (if applicable)
        if config:
            # References to variables are fixed when macros are compiled. Load
            # macro names first so macros in separate files can call one another.
            macro_names = self._extract_macros(
                config=config, env=env, ctx=live_context
            ).keys()
            late_binding_macros: Dict[str, Callable[..., Any]] = {}
            for key in macro_names:

                def late_binding_macro(macro_name: str) -> Callable[..., Any]:
                    return lambda *args, **kwargs: live_context[macro_name](
                        *args, **kwargs
                    )

                late_binding_macros[key] = late_binding_macro(key)

            live_context.update(
                self._extract_macros(
                    config=config,
                    env=env,
                    ctx=live_context | late_binding_macros,
                )
            )

            # FIXME Potentially implement
            # Load config macros, these will take precedence over macros from the path
            # live_context.update(
            #     self._extract_macros_from_config(
            #         config=config, env=env, ctx=live_context
            #     )
            # )

        return live_context

    def construct_render_func(
        self,
        fname: Optional[str] = None,
        config: Optional[FluffConfig] = None,
        context: Optional[Dict[str, Any]] = None,
    ) -> Tuple[Environment, Dict[str, Any], Callable[[str], str]]:
        """Builds and returns objects needed to create and run templates.

        Args:
            fname (Optional[str]): The name of the file.
            config (Optional[dict]): The configuration settings.

        Returns:
            Tuple[Environment, dict, Callable[[str], str]]: A tuple
            containing the following:
                - env (Environment): An instance of the 'Environment' class.
                - live_context (dict): A dictionary containing the live context.
                - render_func (Callable[[str], str]): A callable function
                that is used to instantiate templates.

        """
        # Load the context
        env = self._get_jinja_env(config)
        live_context = self._get_env_context(fname, config, context, env)

        def render_func(in_str: str) -> str:
            """Used by JinjaTracer to instantiate templates.

            This function is a closure capturing internal state from process().
            Note that creating templates involves quite a bit of state known to
            _this_ function but not to JinjaTracer.

            https://www.programiz.com/python-programming/closure
            """
            try:
                template = env.from_string(in_str, globals=live_context)
            except TemplateSyntaxError as err:  # pragma: no cover
                # NOTE: If the template fails to parse, then this clause
                # will be triggered. However in normal that should never
                # happen because the template should already have been
                # validated by the point this is called. Typically that
                # happens when searching for undefined variables.
                raise SQLTemplaterError(
                    f"Late failure to parse jinja template: {err}.",
                    line_no=err.lineno,
                )
            return template.render()

        return env, live_context, render_func

    def _generate_violations_for_undefined_variables(
        self,
        in_str: str,
        syntax_tree: jinja2.nodes.Template,
        undefined_variables: Set[str],
    ) -> List[SQLTemplaterError]:
        """Generates violations for any undefined variables."""
        violations: List[SQLTemplaterError] = []
        if undefined_variables:
            # Go through and find out where they are:
            for template_err_val in self._crawl_tree(
                syntax_tree, undefined_variables, in_str
            ):
                violations.append(template_err_val)
        return violations

    @staticmethod
    def _init_undefined_tracking(
        live_context: Dict[str, Any],
        potentially_undefined_variables: Iterable[str],
        ignore_templating: bool = False,
    ) -> Set[str]:
        """Sets up tracing of undefined template variables.

        NOTE: This works by mutating the `live_context` which
        is being used by the environment.
        """
        # NOTE: This set is modified by the `UndefinedRecorder` when run.
        undefined_variables: Set[str] = set()

        for val in potentially_undefined_variables:
            if val not in live_context:
                if ignore_templating:
                    live_context[val] = DummyUndefined.create(val)
                else:
                    live_context[val] = UndefinedRecorder(val, undefined_variables)

        return undefined_variables

    def process(
        self,
        *,
        in_str: str,
        fname: str,
        context: Optional[Dict[str, Any]] = None,
        config: Optional[FluffConfig] = None,
        # formatter: Optional[FormatterInterface] = None,
    ) -> Tuple[TemplatedFile, List[SQLTemplaterError]]:
        """Process a string and return the new string.

        Note that the arguments are enforced as keywords
        because Templaters can have differences in their `process`
        method signature. A Templater that only supports reading
        from a file would need the following signature:
            process(*, fname, in_str=None, config=None)
            (arguments are swapped)

        Args:
            in_str (str): The input string.
            fname (str, optional): The filename of this string. This is
                mostly for loading config files at runtime.
            config (FluffConfig): A specific config to use for this
                templating operation. Only necessary for some templaters.
            formatter (CallbackFormatter): Optional object for output.

        Raises:
            ValueError: If the 'config' argument is not provided.
            SQLTemplaterError: If templating fails fatally, then this method
                should raise a :obj:`SQLTemplaterError` instead which will be
                caught and displayed appropriately.

        Returns:
            Tuple[TemplatedFile, List[SQLTemplaterError]]: A tuple containing the
            templated file and a list of violations.

        """
        # if not config:  # pragma: no cover
        #     raise ValueError(
        #         "For the jinja templater, the `process()` method requires a config "
        #         "object."
        #     )

        # A nonempty file without Jinja markers renders unchanged. Keep macro
        # and library loading enabled when configured, as either can raise a
        # user-facing error even for a literal-only file.
        if (
            config is not None
            and in_str
            and not re.search(r"\{[{%#]", in_str)
            and not self._get_jinja_env_kwargs(config)
            and not self._get_macros_path(config, "load_macros_from_path")
            and not config.jinja_library_paths
        ):
            full_slice = slice(0, len(in_str))
            return (
                TemplatedFile(
                    source_str=in_str,
                    templated_str=in_str,
                    fname=fname,
                    sliced_file=[TemplatedFileSlice("literal", full_slice, full_slice)],
                    raw_sliced=[RawFileSlice(in_str, "literal", 0)],
                ),
                [],
            )

        env, live_context, render_func = self.construct_render_func(
            fname=fname, config=config, context=context
        )

        # Attempt to identify any undeclared variables or syntax errors.
        # The majority of variables will be found during the _crawl_tree
        # step rather than this first Exception which serves only to catch
        # catastrophic errors.
        try:
            syntax_tree = env.parse(in_str)
            potentially_undefined_variables = meta.find_undeclared_variables(
                syntax_tree
            )
        except Exception as err:
            templater_error = SQLTemplaterError(
                "Failed to parse Jinja syntax. Correct the syntax or select an "
                "alternative templater. Error: " + str(err)
            )
            # Capture a line number if we can.
            if isinstance(err, TemplateSyntaxError):
                templater_error.line_no = err.lineno
            raise templater_error

        undefined_variables = self._init_undefined_tracking(
            live_context,
            potentially_undefined_variables,
            ignore_templating=bool(
                config and (config.ignore_templating or config.jinja_ignore_templating)
            ),
        )

        try:
            # Slice the file once rendered.
            raw_sliced, sliced_file, out_str = self.slice_file(
                in_str,
                render_func=render_func,
                config=config,
            )
            return (
                TemplatedFile(
                    source_str=in_str,
                    templated_str=out_str,
                    fname=fname,
                    sliced_file=sliced_file,
                    raw_sliced=raw_sliced,
                ),
                self._generate_violations_for_undefined_variables(
                    in_str, syntax_tree, undefined_variables
                ),
            )
        except (TemplateError, TypeError, ValueError) as err:
            # Multi-variable loops over an undefined value can fail while
            # unpacking the single element yielded by UndefinedRecorder.
            templater_logger.info("Unrecoverable Jinja Error: %s", err, exc_info=True)
            raise SQLTemplaterError(
                (
                    f"Unrecoverable failure in Jinja templating: {err}. Have you "
                    "correctly configured your variables? "
                    "https://docs.sqlfluff.com/en/latest/perma/variables.html"
                ),
                # We don't have actual line number information, but specify
                # line 1 so users can ignore with "noqa" if they want. (The
                # default is line 0, which can't be ignored because it's not
                # a valid line number.)
                line_no=1,
                line_pos=1,
            )

    def slice_file(
        self,
        raw_str: str,
        render_func: Callable[[str], str],
        config: Optional[FluffConfig] = None,
        append_to_templated: str = "",
    ) -> Tuple[List[RawFileSlice], List[TemplatedFileSlice], str]:
        """Slice the file to determine regions where we can fix.

        Args:
            raw_str (str): The raw string to be sliced.
            render_func (Callable[[str], str]): The rendering function to be used.
            config (optional): Optional configuration.
            append_to_templated: Optional string to append to the template.

        Returns:
            Tuple[List[RawFileSlice], List[TemplatedFileSlice], str]:
                A tuple containing a list of raw file slices, a list of
                templated file slices, and the templated string.

        """
        # The JinjaTracer slicing algorithm is more robust, but it requires
        # us to create and render a second template (not raw_str).

        templater_logger.info("Slicing File Template")
        templater_logger.debug("    Raw String: %r", raw_str[:80])
        analyzer = self._get_jinja_analyzer(
            raw_str, self._get_jinja_env(config), config
        )
        tracer = analyzer.analyze(render_func)
        trace = tracer.trace(append_to_templated=append_to_templated)
        return trace.raw_sliced, trace.sliced_file, trace.templated_str

    @staticmethod
    def _rectify_templated_slices(
        length_deltas: Dict[int, int], sliced_template: List[TemplatedFileSlice]
    ) -> List[TemplatedFileSlice]:
        """This method rectifies the source slices of a variant template.

        :TRICKY: We want to yield variants that _look like_ they were
        rendered from the original template. However, they were actually
        rendered from a modified template, which means they have source
        indices which won't line up with the source files. We correct that
        here by using the length deltas generated earlier from the
        modifications.

        This should ensure that lint issues and fixes for the variants are
        handled correctly and can be combined with those from the original
        template.
        """
        # NOTE: We sort the stack because it's important that it's in order
        # because we're going to be popping from one end of it. There's no
        # guarantee that the items are in a particular order a) because it's
        # a dict and b) because they may have been generated out of order.
        delta_stack = sorted(length_deltas.items(), key=lambda t: t[0])

        adjusted_slices: List[TemplatedFileSlice] = []
        carried_delta = 0
        for tfs in sliced_template:
            if delta_stack:
                idx, d = delta_stack[0]
                if idx == tfs.source_slice.start + carried_delta:
                    adjusted_slices.append(
                        tfs._replace(
                            # "stretch" the slice by adjusting the end more
                            # than the start.
                            source_slice=slice(
                                tfs.source_slice.start + carried_delta,
                                tfs.source_slice.stop + carried_delta - d,
                            )
                        )
                    )
                    carried_delta -= d
                    delta_stack.pop(0)
                    continue

            # No delta match. Just shift evenly.
            adjusted_slices.append(
                tfs._replace(
                    source_slice=slice(
                        tfs.source_slice.start + carried_delta,
                        tfs.source_slice.stop + carried_delta,
                    )
                )
            )
        return adjusted_slices

    @staticmethod
    def _calculate_variant_score(
        raw_sliced: List[RawFileSlice],
        sliced_file: List[TemplatedFileSlice],
        uncovered_slices: Set[int],
        original_source_slices: Dict[int, slice],
    ) -> int:
        """Compute a score for the variant based from size of covered slices.

        NOTE: We need to map this back to the positions in the original
        file, and only have the positions in the modified file here.
        That means we go translate back via the slice index in raw file.
        """
        # First, work out the literal positions in the modified file which
        # are now covered.
        covered_source_positions = {
            tfs.source_slice.start
            for tfs in sliced_file
            if tfs.slice_type == "literal" and not is_zero_slice(tfs.templated_slice)
        }
        # Second, convert these back into indices so we can use them to
        # refer to the unmodified source file.
        covered_raw_slice_idxs = [
            idx
            for idx, raw_slice in enumerate(raw_sliced)
            if raw_slice.source_idx in covered_source_positions
        ]

        return sum(
            slice_length(original_source_slices[idx])
            for idx in covered_raw_slice_idxs
            if idx in uncovered_slices
        )

    def _handle_unreached_code(
        self,
        in_str: str,
        render_func: Callable[[str], str],
        uncovered_slices: Set[int],
        append_to_templated: str = "",
        config: Optional[FluffConfig] = None,
    ) -> Iterator[Tuple[List[RawFileSlice], List[TemplatedFileSlice], str]]:
        """Address uncovered slices by tweaking the template to hit them.

        Args:
            in_str (:obj:`str`): The raw source file.
            render_func (:obj:`callable`): The render func for the templater.
            uncovered_slices (:obj:`set` of :obj:`int`): Indices of slices in the raw
                file which are not rendered in the original rendering. These are the
                slices we'll attempt to hit by modifying the template. NOTE: These are
                indices in the _sequence of slices_, not _character indices_ in the
                raw source file.
            append_to_templated (:obj:`str`, optional): Optional string to append
                to the templated file.
            config (:obj:`FluffConfig`, optional): Optional config object.

        """
        env = self._get_jinja_env(config)
        analyzer = self._get_jinja_analyzer(in_str, env, config)
        tracer_copy = analyzer.analyze(render_func)

        max_variants_generated = 10
        max_variants_returned = 5
        variants: Dict[str, Tuple[int, JinjaTrace, Dict[int, int]]] = {}

        # Create a mapping of the original source slices before modification so
        # we can adjust the positions post-modification.
        original_source_slices = {
            idx: raw_slice.source_slice()
            for idx, raw_slice in enumerate(tracer_copy.raw_sliced)
        }

        for uncovered_slice in sorted(uncovered_slices)[:max_variants_generated]:
            tracer_probe = copy.deepcopy(tracer_copy)
            tracer_trace = copy.deepcopy(tracer_copy)
            override_raw_slices = []
            # `length_deltas` is to keep track of the length changes associated
            # with the changes we're making so we can correct the positions in
            # the resulting template.
            length_deltas: Dict[int, int] = {}
            # Find a path that takes us to 'uncovered_slice'.
            choices = tracer_probe.move_to_slice(uncovered_slice, 0)
            for branch, options in choices.items():
                raw_file_slice = tracer_probe.raw_sliced[branch]
                if raw_file_slice.tag in ("if", "elif"):
                    # Replace the existing "if" of "elif" expression with a new,
                    # hardcoded value that hits the target slice in the template
                    # (here that is options[0]).
                    new_value = "True" if options[0] == branch + 1 else "False"
                    new_source = (
                        f"{env.block_start_string} {raw_file_slice.tag} "
                        f"{new_value} {env.block_end_string}"
                    )
                    tracer_trace.raw_slice_info[
                        raw_file_slice
                    ].alternate_code = new_source
                    override_raw_slices.append(branch)
                    length_deltas[raw_file_slice.source_idx] = len(new_source) - len(
                        raw_file_slice.raw
                    )

            # Render and analyze the template with the overrides.
            variant_key = tuple(
                (
                    cast(str, tracer_trace.raw_slice_info[rs].alternate_code)
                    if idx in override_raw_slices
                    and tracer_trace.raw_slice_info[rs].alternate_code is not None
                    else rs.raw
                )
                for idx, rs in enumerate(tracer_trace.raw_sliced)
            )
            # In some cases (especially with nested if statements), we may
            # generate a variant that duplicates an existing variant. Skip
            # those.
            variant_raw_str = "".join(variant_key)
            if variant_raw_str not in variants:
                analyzer = self._get_jinja_analyzer(variant_raw_str, env, config)
                tracer_trace = analyzer.analyze(render_func)
                try:
                    trace = tracer_trace.trace(
                        append_to_templated=append_to_templated,
                    )
                except Exception:
                    # If we get an error tracing the variant, skip it. This may
                    # happen for a variety of reasons. Basically there's no
                    # guarantee that the variant will be valid Jinja.
                    continue
                else:
                    # Compute a score for the variant based on the size of initially
                    # uncovered literal slices it hits.
                    score = self._calculate_variant_score(
                        raw_sliced=trace.raw_sliced,
                        sliced_file=trace.sliced_file,
                        uncovered_slices=uncovered_slices,
                        original_source_slices=original_source_slices,
                    )

                    variants[variant_raw_str] = (score, trace, length_deltas)

        # Return the top-scoring variants.
        sorted_variants: List[Tuple[int, JinjaTrace, Dict[int, int]]] = sorted(
            variants.values(), key=lambda v: v[0], reverse=True
        )
        for _, trace, deltas in sorted_variants[:max_variants_returned]:
            # Rectify the source slices of the generated template, which should
            # ensure that lint issues and fixes for the variants are handled
            # correctly and can be combined with those from the original template.
            adjusted_slices = self._rectify_templated_slices(
                deltas,
                trace.sliced_file,
            )
            yield (
                tracer_copy.raw_sliced,
                adjusted_slices,
                trace.templated_str,
            )

    @staticmethod
    def _is_trim_tag(raw_slice: RawFileSlice) -> bool:
        return raw_slice.slice_type.startswith("block") and (
            raw_slice.raw.startswith("{%-") or raw_slice.raw.endswith("-%}")
        )

    @classmethod
    def _is_unreached_whitespace_adjacent_to_trim_tag(
        cls, raw_sliced: List[RawFileSlice], idx: int
    ) -> bool:
        raw_slice = raw_sliced[idx]
        if raw_slice.slice_type != "literal" or not raw_slice.raw.isspace():
            return False

        previous_slice = raw_sliced[idx - 1] if idx > 0 else None
        next_slice = raw_sliced[idx + 1] if idx + 1 < len(raw_sliced) else None
        return bool(
            (previous_slice and cls._is_trim_tag(previous_slice))
            or (next_slice and cls._is_trim_tag(next_slice))
        )

    def process_with_variants(
        self,
        *,
        in_str: str,
        fname: str,
        context: Optional[Dict[str, Any]] = None,
        config: Optional[FluffConfig] = None,
        # formatter: Optional[FormatterInterface] = None,
    ) -> Iterator[Tuple[TemplatedFile, List[SQLTemplaterError]]]:
        """Process a string and return one or more variant renderings.

        Note that the arguments are enforced as keywords
        because Templaters can have differences in their
        `process` method signature.
        A Templater that only supports reading from a file
        would need the following signature:
            process(*, fname, in_str=None, config=None)
        (arguments are swapped)

        Args:
            in_str (:obj:`str`): The input string.
            fname (:obj:`str`, optional): The filename of this string. This is
                mostly for loading config files at runtime.
            config (:obj:`FluffConfig`): A specific config to use for this
                templating operation. Only necessary for some templaters.
            formatter (:obj:`CallbackFormatter`): Optional object for output.

        """
        templated_file, violations = self.process(
            in_str=in_str,
            fname=fname,
            context=context,
            config=config,
        )
        yield templated_file, violations

        # Find uncovered code (if any), tweak the template to hit that code.
        # First, identify the literals which _are_ covered.
        covered_literal_positions = {
            tfs.source_slice.start
            for tfs in templated_file.sliced_file
            # It's covered if it's rendered
            if not is_zero_slice(tfs.templated_slice)
        }
        templater_logger.debug(
            "Covered literal positions %s", covered_literal_positions
        )

        uncovered_literal_idxs = {
            idx
            for idx, raw_slice in enumerate(templated_file.raw_sliced)
            if raw_slice.slice_type == "literal"
            and raw_slice.source_idx not in covered_literal_positions
            and not self._is_unreached_whitespace_adjacent_to_trim_tag(
                templated_file.raw_sliced, idx
            )
        }
        templater_logger.debug(
            "Uncovered literals correspond to slices %s", uncovered_literal_idxs
        )

        if not uncovered_literal_idxs:
            return

        # NOTE: No validation required as all validation done in the `.process()`
        # call above.
        _, _, render_func = self.construct_render_func(
            fname=fname, config=config, context=context
        )

        for raw_sliced, sliced_file, templated_str in self._handle_unreached_code(
            in_str, render_func, uncovered_literal_idxs, config=config
        ):
            yield (
                TemplatedFile(
                    source_str=in_str,
                    templated_str=templated_str,
                    fname=fname,
                    sliced_file=sliced_file,
                    raw_sliced=raw_sliced,
                ),
                violations,
            )

    @staticmethod
    def _exclude_macros(macro_path: str, exclude_macros_path: List[str]) -> bool:
        """Determines if a macro is within the exclude macros path.

        These macros will be ignored and not loaded into context

        Args:
            macro_path (str): Str of the path to the macro
            exclude_macros_path (List[str]): Str of the path to the macros to exclude

        Returns:
            bool: True if the macro should be excluded

        """
        for exclude_path in exclude_macros_path:
            macro_path_normalized = os.path.normpath(os.path.abspath(macro_path))
            exclude_path_normalized = os.path.normpath(exclude_path)
            if exclude_path_normalized in macro_path_normalized:
                templater_logger.debug("Skipping this macro file: %s", macro_path)
                return True
        return False


class DummyUndefined(jinja2.Undefined):
    """Acts as a dummy value to try and avoid template failures.

    Inherits from jinja2.Undefined so Jinja's default() filter will
    treat it as a missing value, even though it has a non-empty value
    in normal contexts.
    """

    # Tell Jinja this object is safe to call and does not alter data.
    # https://jinja.palletsprojects.com/en/2.9.x/sandbox/#jinja2.sandbox.SandboxedEnvironment.is_safe_callable
    unsafe_callable = False
    # https://jinja.palletsprojects.com/en/3.0.x/sandbox/#jinja2.sandbox.SandboxedEnvironment.is_safe_callable
    alters_data = False

    def __init__(self, name: str) -> None:
        super().__init__()
        self.name = name

    def __str__(self) -> str:
        return self.name.replace(".", "_")

    @classmethod
    def create(cls, name: str) -> "DummyUndefined":
        """Factory method.

        When ignoring=templating is configured, use 'name' as the value for
        undefined variables. We deliberately avoid recording and reporting
        undefined variables as errors. Using 'name' as the value won't always
        work, but using 'name', combined with implementing the magic methods
        (such as __eq__, see above), works well in most cases.
        """
        templater_logger.debug(
            "Providing dummy value for undefined Jinja variable: %s", name
        )
        result = DummyUndefined(name)
        return result

    def __getattr__(self, item: str) -> "DummyUndefined":
        """Intercept any calls to undefined attributes.

        Args:
            item (str): The name of the attribute.

        Returns:
            object: A dynamically created instance of this class.

        """
        return self.create(f"{self.name}.{item}")

    # Implement the most common magic methods. This helps avoid
    # templating errors for undefined variables.
    # https://www.tutorialsteacher.com/python/magic-methods-in-python
    def _self_impl(self, *args: Any, **kwargs: Any) -> "DummyUndefined":
        """Return an instance of the class itself.

        Args:
            *args: Variable length argument list.
            **kwargs: Arbitrary keyword arguments.

        Returns:
            object: An instance of the class itself.

        """
        return self

    def _bool_impl(self, *args: Any, **kwargs: Any) -> bool:
        """Return a boolean value.

        Args:
            *args: Variable length argument list.
            **kwargs: Arbitrary keyword arguments.

        Returns:
            bool: A boolean value.

        """
        return True

    # We're intentionally changing the behaviour here compared to the base
    # class of Undefined. That means we're going to silence the `assignment`
    # mypy warnings. Operations on an undefined result in another undefined.
    __add__ = __sub__ = __mul__ = _self_impl  # type: ignore[assignment]
    __floordiv__ = __truediv__ = _self_impl  # type: ignore[assignment]
    __mod__ = __pow__ = _self_impl  # type: ignore[assignment]
    __pos__ = __neg__ = _self_impl  # type: ignore[assignment]
    __lshift__ = __rshift__ = _self_impl
    __getitem__ = _self_impl  # type: ignore[assignment]
    __invert__ = _self_impl
    __call__ = _self_impl  # type: ignore[assignment]
    # Boolean operations on an undefined are handled separately.
    __and__ = __or__ = __xor__ = __bool__ = _bool_impl
    __lt__ = __le__ = __ge__ = __gt__ = _bool_impl  # type: ignore[assignment]
    __eq__ = __ne__ = _bool_impl

    def __hash__(self) -> int:  # pragma: no cover
        """Return a constant hash value.

        Returns:
            int: A constant hash value.

        """
        # This is called by the "in" operator, among other things.
        return 0

    def __iter__(self) -> Iterator["DummyUndefined"]:
        """Return an iterator that contains only the instance of the class itself.

        Returns:
            iterator: An iterator.

        """
        return [self].__iter__()


class DBTTestExtension(Extension):
    """Jinja extension to handle the dbt test tag."""

    tags = {"test"}

    def parse(self, parser: jinja2.parser.Parser) -> jinja2.nodes.Macro:
        """Parses out the contents of the test tag."""
        node = jinja2.nodes.Macro(lineno=next(parser.stream).lineno)
        test_name = parser.parse_assign_target(name_only=True).name

        parser.parse_signature(node)
        node.name = f"test_{test_name}"
        node.body = parser.parse_statements(("name:endtest",), drop_needle=True)
        return node


class DBTMaterializationExtension(Extension):
    """Jinja extension to handle the dbt materialization tag.

    dbt defines custom materializations with a block of the form
    ``{% materialization <name>, adapter='<adapter>' %}`` (or ``default``
    instead of ``adapter=...``), which it compiles into a macro called
    ``materialization_<name>_<adapter>``.
    """

    tags = {"materialization"}

    def parse(self, parser: jinja2.parser.Parser) -> jinja2.nodes.Macro:
        """Parses out the contents of the materialization tag."""
        node = jinja2.nodes.Macro(lineno=next(parser.stream).lineno)
        materialization_name = parser.parse_assign_target(name_only=True).name
        adapter_name = "default"
        node.args = []
        node.defaults = []

        while parser.stream.skip_if("comma"):
            target = parser.parse_assign_target(name_only=True)
            if target.name == "default":
                continue
            elif target.name == "adapter":
                parser.stream.expect("assign")
                adapter = parser.parse_expression()
                if not isinstance(adapter, jinja2.nodes.Const):
                    parser.fail(
                        "The adapter of a materialization must be a literal.",
                        adapter.lineno,
                    )
                adapter_name = str(adapter.value)
            elif target.name == "supported_languages":
                # dbt passes this to the materialization macro as a parameter.
                target.set_ctx("param")
                node.args.append(target)
                parser.stream.expect("assign")
                node.defaults.append(parser.parse_expression())
            else:
                parser.fail(
                    f"Unexpected argument {target.name!r} for materialization "
                    f"{materialization_name!r}.",
                    target.lineno,
                )

        if not any(arg.name == "supported_languages" for arg in node.args):
            # Like dbt, default to a materialization which only supports SQL.
            node.args.append(jinja2.nodes.Name("supported_languages", "param"))
            node.defaults.append(jinja2.nodes.List([jinja2.nodes.Const("sql")]))

        node.name = f"materialization_{materialization_name}_{adapter_name}"
        node.body = parser.parse_statements(
            ("name:endmaterialization",), drop_needle=True
        )
        return node


def process_from_rust(
    string: str,
    fname: str,
    config_string: str,
    live_context: Dict[str, Any],
) -> TemplatedFile:
    """Process the call from the rust side."""
    templater = JinjaTemplater(override_context=live_context)
    config = fluff_config_from_json(config_string)
    try:
        (output, errors) = templater.process(
            in_str=string,
            fname=fname,
            context=live_context,
            config=config,
        )
    except Exception as e:
        print("Error: ", e)
        raise e
    if errors:
        raise ValueError("; ".join(str(error) for error in errors))
    return output


def process_variants_from_rust(
    string: str,
    fname: str,
    config_string: str,
    live_context: Dict[str, Any],
) -> List[TemplatedFile]:
    """Process the call from Rust and return all useful render variants."""
    templater = JinjaTemplater(override_context=live_context)
    config = fluff_config_from_json(config_string)
    outputs: List[TemplatedFile] = []
    for output, errors in templater.process_with_variants(
        in_str=string,
        fname=fname,
        context=live_context,
        config=config,
    ):
        if errors:
            raise ValueError("; ".join(str(error) for error in errors))
        outputs.append(output)
    return outputs
