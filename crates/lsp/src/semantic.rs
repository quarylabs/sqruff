//! Builds LSP semantic tokens from sqruff's concrete syntax tree.
//!
//! sqruff's parser already disambiguates the grammar while parsing, emitting a
//! distinct [`SyntaxKind`] for each leaf segment (keyword, literal, operator,
//! function name, ...). That means highlighting reduces to a flat
//! `SyntaxKind -> Highlight` lookup ([`classify`]) over the leaf segments, with
//! no separate query language. Kinds without syntax highlighting are explicitly
//! listed so new dialect kinds require a deliberate classification.

use lsp_types::{SemanticToken, SemanticTokenType, SemanticTokensLegend};
use sqruff_lib::core::linter::core::Linter;
use sqruff_lib::core::plpgsql::{BodyTokenKind, highlight_tokens};
use sqruff_lib_core::dialects::syntax::SyntaxKind;
use sqruff_lib_core::parser::segments::{ErasedSegment, Tables};

/// The highlight buckets we collapse the ~1000 [`SyntaxKind`] variants into.
///
/// The order of this list defines the indices used on the wire, and it must
/// stay in sync with [`legend`] (which maps each bucket to an LSP
/// [`SemanticTokenType`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Highlight {
    Keyword,
    String,
    Number,
    Comment,
    Operator,
    Function,
    Type,
    Variable,
    Parameter,
    Property,
    Macro,
}

/// All highlight buckets, in wire order.
const HIGHLIGHTS: [Highlight; 11] = [
    Highlight::Keyword,
    Highlight::String,
    Highlight::Number,
    Highlight::Comment,
    Highlight::Operator,
    Highlight::Function,
    Highlight::Type,
    Highlight::Variable,
    Highlight::Parameter,
    Highlight::Property,
    Highlight::Macro,
];

impl Highlight {
    /// Index of this bucket in the legend / on the wire.
    fn token_type(self) -> u32 {
        HIGHLIGHTS.iter().position(|&h| h == self).unwrap() as u32
    }

    fn semantic_token_type(self) -> SemanticTokenType {
        match self {
            Highlight::Keyword => SemanticTokenType::KEYWORD,
            Highlight::String => SemanticTokenType::STRING,
            Highlight::Number => SemanticTokenType::NUMBER,
            Highlight::Comment => SemanticTokenType::COMMENT,
            Highlight::Operator => SemanticTokenType::OPERATOR,
            Highlight::Function => SemanticTokenType::FUNCTION,
            Highlight::Type => SemanticTokenType::TYPE,
            Highlight::Variable => SemanticTokenType::VARIABLE,
            Highlight::Parameter => SemanticTokenType::PARAMETER,
            Highlight::Property => SemanticTokenType::PROPERTY,
            Highlight::Macro => SemanticTokenType::MACRO,
        }
    }
}

/// The legend advertised at initialize time. The token type ordering matches
/// [`HIGHLIGHTS`]; we expose no modifiers yet.
pub fn legend() -> SemanticTokensLegend {
    SemanticTokensLegend {
        token_types: HIGHLIGHTS.iter().map(|h| h.semantic_token_type()).collect(),
        token_modifiers: Vec::new(),
    }
}

/// Map a leaf [`SyntaxKind`] to a highlight bucket, or `None` to leave it
/// un-highlighted.
pub(crate) fn classify(kind: SyntaxKind) -> Option<Highlight> {
    use SyntaxKind::*;

    let highlight = match kind {
        // Keywords and keyword-like constants.
        Keyword | BareFunction | NullLiteral | BooleanLiteral | DatePart | DatePartWeek => {
            Highlight::Keyword
        }

        // Numeric literals.
        NumericLiteral | IntegerLiteral | DollarNumericLiteral | BitStringLiteral | ColumnIndex
        | RawColumnIndex => Highlight::Number,

        // String / quoted literals.
        QuotedLiteral
        | RawQuotedLiteral
        | RawFileLiteral
        | BytesQuotedLiteral
        | SignedQuotedLiteral
        | DateConstructorLiteral
        | FileLiteral
        | DollarLiteral
        | PasswordLiteral
        | CatalogSyncNamespaceFlattenDelimeter
        | AtSignLiteral => Highlight::String,

        // Comments.
        Comment | InlineComment | BlockComment => Highlight::Comment,

        // Operators.
        BinaryOperator
        | AttributeIndicator
        | FactorialOperator
        | Commutator
        | ComparisonOperator
        | RawComparisonOperator
        | AssignmentOperator
        | CastingOperator
        | TryCastingOperator
        | LikeOperator
        | GlobOperator
        | UnpackingOperator
        | WalrusOperator
        | JsonOperator
        | ParameterAssigner
        | PowerOperator
        | FunctionAssigner
        | SignIndicator
        | Plus
        | PlusJoinSymbol
        | Minus
        | Divide
        | DoubleDivide
        | DoubleEquals
        | Star
        | Percent
        | Caret
        | Tilde
        | Negator
        | Ampersand
        | Pipe
        | VerticalBar
        | Not
        | RightArrow
        | Lambda
        | Dash => Highlight::Operator,

        // Function / procedure names.
        DatatypeMethodNameIdentifier
        | FunctionNameIdentifier
        | ProcedureNameIdentifier
        | SystemFunctionName => Highlight::Function,

        // Type names.
        CharacterSet | DataTypeIdentifier | PrimitiveType => Highlight::Type,

        // Parameters.
        Parameter | PipelineParameter => Highlight::Parameter,

        // Variables / placeholders.
        Variable | TsqlVariable | HiveVariable | Placeholder => Highlight::Macro,

        // Property-style identifiers.
        PropertyNameIdentifier | PropertiesNakedIdentifier | WidgetNameIdentifier => {
            Highlight::Property
        }

        // Generic identifiers (column / table / object references resolve to
        // these at the leaf level).
        NakedIdentifier | QuotedIdentifier | Identifier | NakedIdentifierAll => Highlight::Variable,

        // Explicitly un-highlighted (punctuation, brackets, structural nodes,
        // meta, and grammar-only nodes). New SyntaxKind variants must be added
        // here or classified above.
        Unparsable
        | File
        | ColumnReference
        | DatatypeMethod
        | ObjectReference
        | Expression
        | WildcardIdentifier
        | Function
        | ChainedFunctionCall
        | FunctionContents
        | HavingClause
        | PathSegment
        | LimitClause
        | CubeRollupClause
        | GroupingSetsClause
        | GroupingExpressionList
        | SetClause
        | FetchClause
        | FunctionDefinition
        | AlgorithmOption
        | LockClause
        | LockOption
        | WaitOption
        | AlterSequenceOptionsSegment
        | RoleReference
        | TablespaceReference
        | ExtensionReference
        | TagReference
        | ColumnDefinition
        | ColumnConstraintSegment
        | CommentClause
        | CheckOptionClause
        | TableEndClause
        | MergeMatch
        | MergeWhenNotMatchedBySourceClause
        | MergeWhenNotMatchedClause
        | MergeInsertClause
        | MergeUpdateClause
        | MergeDeleteClause
        | MergeTreeOrderByClause
        | SetClauseList
        | TableReference
        | GroupbyClause
        | FrameClause
        | WithCompoundStatement
        | CommonTableExpression
        | CTEColumnList
        | ReferencedColumnList
        | TriggerReference
        | TableConstraint
        | JoinOnCondition
        | DatabaseReference
        | CollationReference
        | OverClause
        | NamedWindow
        | WindowSpecification
        | PartitionbyClause
        | JoinClause
        | DropTriggerStatement
        | SampleExpression
        | TableExpression
        | CreateTriggerStatement
        | DropModelStatement
        | DescribeStatement
        | UseStatement
        | ExplainStatement
        | CreateSequenceStatement
        | CreateSequenceOptionsSegment
        | AlterSequenceStatement
        | DropSequenceStatement
        | DropCastStatement
        | CreateFunctionStatement
        | CreateDataMetricFunctionStatement
        | DropFunctionStatement
        | CreateModelStatement
        | CreateViewStatement
        | DeleteStatement
        | UpdateStatement
        | CreateCastStatement
        | CreateRoleStatement
        | DropRoleStatement
        | AlterTableStatement
        | CreateSchemaStatement
        | SetSchemaStatement
        | DropSchemaStatement
        | DropTypeStatement
        | CreateDatabaseStatement
        | DropDatabaseStatement
        | FunctionParameterList
        | CreateIndexStatement
        | DropIndexStatement
        | CreateTableStatement
        | AccessObject
        | AccessPermission
        | AccessPermissions
        | AccessSchemaObject
        | AccessSchemaPluralObject
        | AccessStatement
        | AccessTarget
        | InsertStatement
        | InvalidateMetadataStatement
        | TransactionStatement
        | DropTableStatement
        | DropViewStatement
        | CreateUserStatement
        | DropUserStatement
        | DropProfileStatement
        | DropClusterStatement
        | ArrayExpression
        | LocalAlias
        | MergeStatement
        | IndexColumnDefinition
        | AggregateOrderByClause
        | FunctionName
        | CaseExpression
        | WhenClause
        | ElseClause
        | PreWhereClause
        | WhereClause
        | SetOperator
        | ValuesClause
        | EmptyStructLiteral
        | ObjectLiteral
        | ObjectLiteralElement
        | ObjectType
        | ObjectTypeSchema
        | TimeZoneGrammar
        | BracketedArguments
        | DataType
        | IntervalDataType
        | AliasColumnList
        | AliasExpression
        | ArrayAccessor
        | ArrayLiteral
        | TypedArrayLiteral
        | StructType
        | StructLiteral
        | TypedStructLiteral
        | IntervalExpression
        | ArrayType
        | ArrayTypeSuffix
        | SizedArrayType
        | SelectStatement
        | OverlapsClause
        | SelectClause
        | Statement
        | WithNoSchemaBindingClause
        | WithDataClause
        | SetExpression
        | FromClause
        | EmptyStructLiteralBrackets
        | WildcardExpression
        | OrderbyClause
        | TruncateStatement
        | FromExpression
        | FromExpressionElement
        | FromInsertClause
        | FromInsertSourceClause
        | FromInsertStatement
        | OracleIndexPhysicalAttributes
        | OraclePhysicalAttributes
        | SelectClauseModifier
        | NamedWindowExpression
        | SelectClauseElement
        | QualifyClause
        | MultiStatementSegment
        | AssertStatement
        | ForInStatements
        | ForInStatement
        | RepeatStatements
        | RepeatStatement
        | RepeatLoopStatement
        | IfStatements
        | IfStatement
        | LoopStatements
        | LoopStatement
        | ScriptingBreakStatement
        | ScriptingCaseStatement
        | WhileStatements
        | WhileStatement
        | SelectExceptClause
        | SelectApplyClause
        | SelectReplaceClause
        | StructTypeSchema
        | StorageClause
        | TableTypeSchema
        | Tuple
        | NamedArgument
        | DeclareSegment
        | SetSegment
        | UsingIndexClause
        | PartitionBySegment
        | ClusterBySegment
        | OptionsSegment
        | CreateExternalTableAsSelectStatement
        | CreateExternalTableStatement
        | AlterViewStatement
        | CreateMaterializedViewStatement
        | CreateDictionaryStatement
        | AlterMaterializedViewSetOptionsStatement
        | DropMaterializedViewStatement
        | ParameterizedExpression
        | PivotForClause
        | FromPivotExpression
        | UnpivotClause
        | FromUnpivotExpression
        | NotMatchedByTargetClause
        | MergeWhenMatchedClause
        | ProcedureName
        | ExportStatement
        | ExportTableMetadataStatement
        | ProcedureParameterList
        | ProcedureStatements
        | CallStatement
        | CallWithAnonymousProcedure
        | ReturnStatement
        | BreakStatement
        | LeaveStatement
        | ContinueStatement
        | RaiseStatement
        | PsqlVariable
        | DatetimeTypeIdentifier
        | DatetimeLiteral
        | IndexAccessMethod
        | OperatorClassReference
        | DefinitionParameter
        | DefinitionParameters
        | RelationOption
        | RelationOptions
        | AlterFunctionActionSegment
        | AlterProcedureActionSegment
        | AlterProcedureStatement
        | DropProcedureStatement
        | WktGeometryType
        | IntoClause
        | ForClause
        | ForPortionOfClause
        | AlterRoleStatement
        | ExplainOption
        | CreateTableAsStatement
        | AlterPublicationStatement
        | CreatePublicationStatement
        | PublicationObjects
        | PublicationTable
        | PublicationReference
        | DropExtensionStatement
        | CreateExtensionStatement
        | VersionIdentifier
        | AlterTableActionSegment
        | DropPublicationStatement
        | AlterMaterializedViewStatement
        | AlterMaterializedViewActionSegment
        | RefreshMaterializedViewStatement
        | WithCheckOption
        | AlterPolicyStatement
        | AlterDatabaseScopedConfigurationStatement
        | AlterDatabaseStatement
        | VacuumStatement
        | LikeOptionSegment
        | PartitionBoundSpec
        | IndexParameters
        | ReferentialActionSegment
        | IndexElement
        | ExclusionConstraintElement
        | AlterDefaultPrivilegesStatement
        | AlterDefaultPrivilegesObjectPrivilege
        | AlterDefaultPrivilegesSchemaObject
        | AlterDefaultPrivilegesToFromRoles
        | AlterDefaultPrivilegesGrant
        | DropOwnedStatement
        | ReassignOwnedStatement
        | IndexElementOptions
        | AlterDefaultPrivilegesRevoke
        | AlterIndexStatement
        | ReindexStatementSegment
        | ReindexStatement
        | AttachStatement
        | DetachStatement
        | AnalyzeStatement
        | AlterTrigger
        | OperationClassReference
        | ConflictAction
        | ConflictTarget
        | SetStatement
        | SetDefaultRoleStatement
        | CreatePolicyStatement
        | CreateDomainStatement
        | AlterDomainStatement
        | DropDomainStatement
        | DropPolicyStatement
        | LoadStatement
        | ResetStatement
        | ListenStatement
        | NotifyStatement
        | UnlistenStatement
        | ClusterStatement
        | LanguageClause
        | DoStatement
        | CreateUserMappingStatement
        | ImportForeignSchemaStatement
        | CreateServerStatement
        | CreateCollationStatement
        | AlterTypeStatement
        | CreateTypeStatement
        | LockTableStatement
        | LockingClause
        | CopyStatement
        | DiscardStatement
        | AlterSchemaStatement
        | ServerReference
        | ArrayJoinClause
        | TableEngineFunction
        | OnClusterClause
        | Engine
        | EngineFunction
        | DatabaseEngine
        | ColumnTtlSegment
        | TableTtlSegment
        | DropDictionaryStatement
        | DropQuotaStatement
        | DropSettingProfileStatement
        | SystemMergesSegment
        | SystemTtlMergesSegment
        | SystemMovesSegment
        | SystemReplicaSegment
        | SystemFilesystemSegment
        | SystemReplicatedSegment
        | SystemReplicationSegment
        | SystemFetchesSegment
        | SystemDistributedSegment
        | SystemModelSegment
        | SystemFileSegment
        | SystemUnfreezeSegment
        | SystemStatement
        | ConnectbyClause
        | CallSegment
        | WithingroupClause
        | PatternExpression
        | MatchRecognizeClause
        | ChangesClause
        | MatchConditionClause
        | FromAtExpression
        | FromBeforeExpression
        | SnowflakeKeywordExpression
        | SemiStructuredExpression
        | SelectExcludeClause
        | SelectIlikeClause
        | SelectRenameClause
        | AlterTableTableColumnAction
        | AlterTableClusteringAction
        | AlterTableConstraintAction
        | AlterWarehouseStatement
        | AlterShareStatement
        | AlterStorageIntegrationStatement
        | AlterExternalTableStatement
        | CommentEqualsClause
        | TagBracketedEquals
        | TagEquals
        | CreateCloneStatement
        | CreateDatabaseFromShareStatement
        | CreateProcedureStatement
        | ScriptingBlockStatement
        | ScriptingLetStatement
        | AlterFunctionStatement
        | CreateExternalFunctionStatement
        | WarehouseObjectProperties
        | ConstraintPropertiesSegment
        | IndexPropertiesSegment
        | CopyOptions
        | SchemaObjectProperties
        | CreateTaskStatement
        | CreateAlertStatement
        | AlterAlertStatement
        | AlertCondition
        | SnowflakeTaskExpressionSegment
        | CreateStatement
        | DefineStatement
        | CreateFileFormatSegment
        | AlterFileFormatSegment
        | CsvFileFormatTypeParameters
        | JsonFileFormatTypeParameters
        | AvroFileFormatTypeParameters
        | OrcFileFormatTypeParameters
        | ParquetFileFormatTypeParameters
        | XmlFileFormatTypeParameters
        | AlterPipeSegment
        | FileFormatSegment
        | FormatTypeOptions
        | CopyIntoLocationStatement
        | CopyIntoTableStatement
        | StorageLocation
        | StageParameters
        | S3ExternalStageParameters
        | GcsExternalStageParameters
        | AzureBlobStorageExternalStageParameters
        | CreateStageStatement
        | DefinePipeStatement
        | DefineStageStatement
        | AlterStageStatement
        | CreateStreamStatement
        | AlterStreamStatement
        | ShowStatement
        | UsingExternalFunctionStatement
        | AlterUserStatement
        | AlterSessionStatement
        | AlterSessionSetStatement
        | AlterSessionUnsetClause
        | AlterTaskStatement
        | AlterTaskSpecialSetClause
        | AlterTaskSetClause
        | AlterTaskUnsetClause
        | ExecuteTaskClause
        | UndropStatement
        | CommentStatement
        | DropExternalTableStatement
        | ListStatement
        | GetStatement
        | PutStatement
        | RemoveStatement
        | CastExpression
        | DropObjectStatement
        | UnsetStatement
        | SqlConfOption
        | CreateWidgetStatement
        | ReplaceTableStatement
        | RemoveWidgetStatement
        | UseDatabaseStatement
        | InsertOverwriteDirectoryStatement
        | InsertOverwriteDirectoryHiveFmtStatement
        | LoadDataStatement
        | ClusterByClause
        | DistributeByClause
        | HintFunction
        | SelectHint
        | WithCubeRollupClause
        | SortByClause
        | LateralViewClause
        | PivotClause
        | TransformClause
        | AddFileStatement
        | AddJarStatement
        | AnalyzeTableStatement
        | CacheTable
        | ClearCache
        | ListFileStatement
        | ListJarStatement
        | RefreshStatement
        | UncacheTable
        | FileReference
        | GeneratedColumnDefinition
        | IntervalLiteral
        | DescribeHistoryStatement
        | DescribeDetailStatement
        | GenerateManifestFileStatement
        | ConvertToDeltaStatement
        | RestoreDatabaseStatement
        | RestoreTableStatement
        | ConstraintStatement
        | ApplyChangesIntoStatement
        | CdcSpecificationSegment
        | CreateFlowStatement
        | FlowReference
        | UsingClause
        | DataSourceFormat
        | IcebergTransformation
        | MsckRepairTableStatement
        | RowDataType
        | RowMovementClause
        | RowFormatClause
        | SkewedByClause
        | Bracketed
        | EndOfFile
        | Whitespace
        | Newline
        | Unlexable
        | StartBracket
        | EndBracket
        | Raw
        | Dot
        | Comma
        | EmitsSegment
        | Literal
        | Meta
        | BindColon
        | Colon
        | PsqlVariableColon
        | TernaryColon
        | StatementTerminator
        | StartSquareBracket
        | EndSquareBracket
        | StartCurlyBracket
        | Word
        | DoubleQuote
        | SingleQuote
        | Semicolon
        | BackQuote
        | DollarQuote
        | DollarQuotedLiteral
        | Question
        | EndCurlyBracket
        | Dedent
        | Indent
        | Implicit
        | QuestionMark
        | UdfBody
        | StartAngleBracket
        | EndAngleBracket
        | ProcedureOption
        | ExportOption
        | Symbol
        | ExecuteScriptStatement
        | Batch
        | PivotColumnReference
        | IntoTableClause
        | PasswordAuth
        | ExecuteAsClause
        | ExecuteImmediateClause
        | UnicodeSingleQuote
        | EscapedSingleQuote
        | UnicodeDoubleQuote
        | UnicodeEscapeValue
        | At
        | FileKeyword
        | SemanticView
        | SemanticViewDimension
        | SemanticViewDimensionsClause
        | SemanticViewExpression
        | SemanticViewFact
        | SemanticViewFactsClause
        | SemanticViewFieldReference
        | SemanticViewMetric
        | SemanticViewMetricsClause
        | SemanticViewObjectReference
        | SemanticViewWhereClause
        | SemiStructuredElement
        | BytesDoubleQuote
        | BytesSingleQuote
        | FileFormat
        | FileType
        | StartHint
        | EndHint
        | UnquotedFilePath
        | Dollar
        | StageEncryptionOption
        | BucketPath
        | QuotedStar
        | StagePath
        | ColumnSelector
        | ExcludeBracketClose
        | WarehouseSize
        | WarehouseGeneration
        | ExcludeBracketOpen
        | SymlinkFormatManifest
        | StartExcludeBracket
        | CompressionType
        | CopyOnErrorOption
        | ColumnIndexIdentifierSegment
        | ScalingPolicy
        | ValidationModeOption
        | EndExcludeBracket
        | IdentifierList
        | TemplateLoop
        | ColonDelimiter
        | SqlcmdOperator
        | Slice
        | TableEndClauseSegment
        | PragmaStatement
        | PragmaReference
        | Slash
        | DataFormatSegment
        | AuthorizationSegment
        | ColumnAttributeSegment
        | ShowModelStatement
        | CreateExternalSchemaStatement
        | CreateLibraryStatement
        | UnloadStatement
        | DeclareStatement
        | FetchStatement
        | CloseStatement
        | CreateDatashareStatement
        | DescDatashareStatement
        | DropDatashareStatement
        | ShowDatasharesStatement
        | GrantDatashareStatement
        | CreateRlsPolicyStatement
        | ManageRlsPolicyStatement
        | DropRlsPolicyStatement
        | AnalyzeCompressionStatement
        | PartitionedBySegment
        | RowFormatDelimitedSegment
        | ObjectUnpivoting
        | ArrayUnnesting
        | AlterGroup
        | CreateGroup
        | ListaggOverflowClauseSegment
        | UnorderedSelectStatementSegment
        | MapLiteral
        | MapLiteralElement
        | MapType
        | MapTypeSchema
        | PrepareStatement
        | ExecuteStatement
        | RenameTableStatement
        | ActionParameter
        | AggregateClause
        | AggregateOrderBy
        | AliasOperator
        | AllowConnections
        | AlterAccountStatement
        | AlterAggregateStatement
        | AlterBiCapacityStatement
        | AlterCapacityStatement
        | AlterCatalogStatement
        | AlterDynamicTableColumnAction
        | AlterDynamicTableStatement
        | AlterEventStatement
        | AlterExtensionStatement
        | AlterExternalVolumeStatement
        | AlterForeignTableActionSegment
        | AlterForeignTableStatement
        | AlterMaskingPolicy
        | AlterMasterKeyStatement
        | AlterNetworkPolicyStatement
        | AlterOptionSegment
        | AlterOrganizationStatement
        | AlterPartitionFunctionStatement
        | AlterPartitionSchemeStatement
        | AlterPasswordPolicyStatement
        | AlterProjectStatement
        | AlterReservationStatement
        | AlterResourceMonitorStatement
        | AlterRowAccessPolicyStatement
        | AlterSecurityPolicyStatement
        | AlterStatisticsStatement
        | AlterStreamlitStatement
        | AlterSubscription
        | AlterTableSwitchStatement
        | AlterTagStatement
        | AlterTextSearchConfigurationStatement
        | AlterVolumeStatement
        | ArnCatalogSchemaSegment
        | ArrayTypeSchema
        | AtSign
        | AtomicBeginEndBlock
        | Atsign
        | AutoOption
        | BackupStorageRedundancy
        | BeginEndBlock
        | BeginStatement
        | BinaryLiteral
        | BindVariable
        | BitValueLiteral
        | BracketedIndexColumnListGrammar
        | BulkInsertStatement
        | BulkInsertWithSegment
        | ByteLengthLiteral
        | CallOperator
        | CatalogReference
        | CharacteristicStatement
        | CheckConstraintGrammar
        | CheckTableStatement
        | ChecksumTableStatement
        | CloseCursorStatement
        | ClusterbyClause
        | Code
        | CollationClause
        | ColonLiteral
        | ColonPrefix
        | ColumnPathOperator
        | ColumnPropertiesSegment
        | ColumnTypeReference
        | ColumnsExpression
        | Command
        | CommandCell
        | CompatibilityLevel
        | CompositeValueExpansion
        | ComputedColumnDefinition
        | ConflictClause
        | ConnectionConstraintGrammar
        | ConnectionLimitSegment
        | CopyFilesIntoLocationStatement
        | CreateAggregateStatement
        | CreateAssignmentStatement
        | CreateAuthenticationPolicySegment
        | CreateCapacityStatement
        | CreateCatalogStatement
        | CreateColumnstoreIndexStatement
        | CreateCortexSearchServiceStatement
        | CreateCredentialStatement
        | AlterCredentialStatement
        | CreateDatabaseRoleStatement
        | CreateDatabaseScopedCredentialStatement
        | CreateDatabaseWithOptions
        | CreateDbtProjectStatement
        | CreateDcmProjectStatement
        | CreateMcpServerStatement
        | CreateEventStatement
        | CreateEventTableStatement
        | CreateExternalDataSourceStatement
        | CreateExternalFileFormat
        | CreateExternalVolumeStatement
        | CreateForeignDataWrapper
        | CreateForeignTableStatement
        | CreateFulltextCatalogStatement
        | CreateFulltextIndexStatement
        | CreateFulltextStoplistStatement
        | AlterFulltextIndexStatement
        | DropFulltextIndexStatement
        | CreateLoginStatement
        | CreateMasterKeyStatement
        | CreateMaterializedViewAsReplicaOfStatement
        | CreateOperatorStatement
        | CreateOptionSegment
        | CreatePartitionFunctionStatement
        | CreatePartitionSchemeStatement
        | CreatePasswordPolicyStatement
        | CreateReservationStatement
        | CreateResourceMonitorStatement
        | CreateRowAccessPolicyStatement
        | CreateSearchIndexStatement
        | CreateSecurityPolicyStatement
        | CreateServerRoleStatement
        | CreateXmlSchemaCollectionStatement
        | CreateSnapshotTableStatement
        | CreateSqlFunctionStatement
        | CreateStatisticsStatement
        | CreateStreamlitStatement
        | CreateSubscription
        | CreateSynonymStatement
        | CreateTableAsSelectStatement
        | CreateTableCloneStatement
        | CreateTableFunctionStatement
        | CreateTableGraphStatement
        | CreateTableUsingStatement
        | CreateTextSearchConfigurationStatement
        | CreateTrigger
        | CreateVectorIndexStatement
        | CreateVirtualTableStatement
        | CreateVolumeStatement
        | CursorDefinition
        | CursorFetchSegment
        | CursorOpenCloseSegment
        | DataGovernancePolicyTagActionSegment
        | DatabaseRoleReference
        | DateFormat
        | DeallocateCursorStatement
        | DeallocateSegment
        | DeallocateStatement
        | DeclareOrReplaceVariableStatement
        | DefaultCollate
        | DefinerSegment
        | DeleteTargetTable
        | DelimiterStatement
        | DisableTrigger
        | DistributebyClause
        | DoubleAmpersand
        | DoubleAtSignLiteral
        | DoubleVerticalBar
        | DropAggregateStatement
        | DropAssignmentStatement
        | DropCapacityStatement
        | DropCatalogStatement
        | DropCollationStatement
        | DropColumnClause
        | DropCredentialStatement
        | DropDynamicTableSegment
        | DropEventStatement
        | DropExternalVolumeStatement
        | DropForeignTableStatement
        | DropIcebergTableStatement
        | DropMasterKeyStatement
        | DropModelstatement
        | DropPasswordPolicyStatement
        | DropReservationStatement
        | DropResourceMonitorStatement
        | DropRowAccessPolicyStatement
        | DropSearchIndexStatement
        | DropSecurityPolicy
        | DropStatement
        | DropStatisticsStatement
        | DropSubscription
        | DropSynonymStatement
        | DropTableFunctionStatement
        | DropTextSearchConfigurationStatement
        | DropTrigger
        | DropVectorIndexStatement
        | DropVolumeStatement
        | DynamicTableLagIntervalSegment
        | DynamicTableOptions
        | Edition
        | EncryptedWithGrammar
        | ExceptionBlockStatement
        | ExceptionCode
        | ExecuteArrow
        | ExecuteImmediate
        | ExecuteOption
        | ExecuteSegment
        | ExtendClause
        | ExternalAccessIntegrationEquals
        | ExternalFileDelimitedTextClause
        | ExternalFileDelimitedTextFormatOptionsClause
        | ExternalFileDeltaClause
        | ExternalFileJsonClause
        | ExternalFileOrcClause
        | ExternalFileParquetClause
        | ExternalFileRcClause
        | ExternalLocation
        | ExternalVolumeReference
        | FatRightArrow
        | FetchCursorStatement
        | FileCompression
        | FileEncoding
        | FileSpec
        | FileSpecFileGrowth
        | FileSpecFileName
        | FileSpecMaxSize
        | FileSpecNewName
        | FileSpecSize
        | FileSpecWithoutBracket
        | FilegroupClause
        | FilegroupName
        | FilestreamOnOptionStatement
        | FlushStatement
        | ForSystemTimeAsOfSegment
        | FormatClause
        | FromDatashareClause
        | FromIntegrationClause
        | FullTextSearchOperator
        | FunctionOptionSegment
        | FunctionParameterListWithComments
        | GetDiagnosticsSegment
        | GoStatement
        | GotoStatement
        | GrantToSegment
        | GraphTableConstraint
        | GroupAndOrderbyClause
        | HashIdentifier
        | HashPrefix
        | HelpStatement
        | HexadecimalLiteral
        | IamRoleClause
        | IcebergTableOptions
        | IdentifierClauseSegment
        | IdentityGrammar
        | IfClause
        | IfStatementList
        | IfThenStatement
        | IndexHintClause
        | IndexOption
        | IndexReference
        | IndexType
        | InitializeType
        | InlineDollarSign
        | InlinePathOperator
        | InsertRowAlias
        | IntoOutfileClause
        | IsolationClause
        | IsolationLevelClause
        | IterateStatement
        | JsonPath
        | LabelSegment
        | LambdaArrow
        | LambdaExpression
        | LambdaFunction
        | LeadingDot
        | LimitClauseComponent
        | ListComprehension
        | ListaggOverflowClause
        | LocalAliasSegment
        | LogLevelEquals
        | LogicalFileName
        | LoginUserSegment
        | MagicCellSegment
        | BareMagicCell
        | MagicLine
        | MagicSingleLine
        | MagicStart
        | MaskStatement
        | MasterKeyEncryptionOption
        | MatchCondition
        | MaxDuration
        | MaxLiteral
        | MetaCommand
        | MetaCommandQueryBuffer
        | MetaCommandStatement
        | MetricLevelEquals
        | AutoEventLoggingEquals
        | PsqlCopyCommand
        | PsqlCopyMetaCommandStatement
        | PostgresCopyStdinDataStatement
        | PsqlSetCommand
        | PsqlSetMetaCommandStatement
        | MlTableExpression
        | MsckTableStatement
        | NotOperator
        | NotebookStart
        | ObevoAnnotation
        | OffsetClause
        | OnPartitionOrFilegroupStatement
        | OnPartitionsClause
        | OpenCursorStatement
        | OpenSymmetricKeyStatement
        | ContainstableSegment
        | OpenjsonSegment
        | OpenjsonWithClause
        | OpenquerySegment
        | OpenrowsetSegment
        | OpenrowsetWithClause
        | OpenxmlSegment
        | Operator
        | OptimizeTableStatement
        | Option
        | OptionClause
        | OptionIndicator
        | OutputClause
        | ParameterDirection
        | PartitionClause
        | PartitionSchemeClause
        | PartitionSchemeName
        | PasswordPolicyOptions
        | PasswordPolicyReference
        | PeriodSegment
        | PgTrgmOperator
        | PgvectorOperator
        | PipeOperator
        | PipeOperatorClause
        | PipeStatement
        | PivotOperator
        | PositionalSubstitutionVariable
        | PostTableExpression
        | PostgisOperator
        | PrepareSegment
        | PrewhereClause
        | PrintStatement
        | ProcedureStatement
        | PurgeBinaryLogsStatement
        | QualifiedOperator
        | QueryHintSegment
        | QuestionLiteral
        | RaiserrorStatement
        | RawDoubleQuote
        | RawSingleQuote
        | ReconfigureStatement
        | ReferencesConstraintGrammar
        | RelationalIndexOptions
        | RenameColumnClause
        | RenameStatement
        | RepairTableStatement
        | ReplaceStatement
        | ResetMasterStatement
        | ResetSessionAuthorizationStatement
        | ResignalSegment
        | ResourceConstraint
        | ResourceMonitorOptions
        | ReturnSegment
        | ReturningClause
        | SchemaReference
        | ScriptingDeclareStatement
        | ScriptingIfStatement
        | ScriptingRaiseStatement
        | SearchOptimizationAction
        | SecurityLabelStatement
        | SelectVariableAssignment
        | SequenceNextValue
        | SequenceReference
        | SequenceValueForExpression
        | SerdeMethod
        | ServiceObjective
        | SetConfigValue
        | SetConstraintStatement
        | SetContextInfoStatement
        | SetLanguageStatement
        | SetLocalVariableSegment
        | SetNamesStatement
        | SetOperatorClause
        | SetSessionAuthorizationStatement
        | SetSessionStatement
        | SetTimezoneStatement
        | SetTransactionStatement
        | SetVariableStatement
        | SettingsClause
        | SimplifiedPivot
        | SimplifiedUnpivot
        | SingleQuoteWithN
        | SizeLiteral
        | SizePrefix
        | SortbyClause
        | SqlcmdCommandSegment
        | SquareQuote
        | StatisticsReference
        | StoringSegment
        | SubscriptionReference
        | SubstitutionVariable
        | SynonymReference
        | SystemVariable
        | SystemTimePartition
        | TableClausesSegment
        | TableClusterByClause
        | TableColumnCommentAction
        | TableDistributionClause
        | TableDistributionIndexClause
        | TableIndexClause
        | TableIndexSegment
        | TableLocationClause
        | TableOptionStatement
        | TableOptions
        | TableSpecificationSegment
        | TagStatement
        | TemporalQuery
        | TextimageOnOptionStatement
        | ThrowStatement
        | TraceLevelEquals
        | ExchangeDictionariesStatement
        | ExchangeTablesStatement
        | TruncateDatabase
        | TruncateTable
        | TruncateTables
        | TryCatch
        | TupleTypeSchema
        | UndropSchemaStatement
        | UnpivotMultiColumn
        | UnpivotOperator
        | UnpivotSingleColumn
        | UnquotedRelativeSqlFilePath
        | UpdateStatisticsStatement
        | UpsertClause
        | UpsertClauseList
        | UseCatalogStatement
        | VolumeReference
        | WaitforStatement
        | WildcardExclude
        | WildcardPatternMatching
        | WildcardRename
        | WildcardReplace
        | WithCheckOptions
        | WithFill
        | WithRollupClause
        | WithinGroupClause
        | WithordinalityClause
        | OracleAtSign
        | OraclePowerOperator
        | OracleAssignmentOperator
        | HierarchicalQueryClause
        | PivotSegment
        | UnpivotSegment
        | TriggerCorrelationName
        | OracleBindVariable
        | AlterTableProperties
        | AlterTableOnlineDDLOption
        | AlterTableColumnClauses
        | AlterTableConstraintClauses
        | IndexTypeReference
        | ExecuteFileStatement
        | SlashBufferExecutor
        | OracleBatch
        | SqlplusSetStatement
        | OracleCommentStatement
        | OracleCreateProcedureStatement
        | OracleDropProcedureStatement
        | OracleDeclareSegment
        | OracleColumnTypeReference
        | OracleRowTypeReference
        | CollectionType
        | RecordType
        | RefCursorType
        | DeclareCursorVariable
        | OracleExecuteImmediateStatement
        | OracleBeginEndBlock
        | OracleCreateFunctionStatement
        | OracleAlterFunctionStatement
        | OracleCreateTypeStatement
        | OracleTypeReference
        | OracleCreateTypeBodyStatement
        | OracleCreatePackageBodyStatement
        | OracleCreatePackageStatement
        | OraclePackageReference
        | OracleAlterPackageStatement
        | OracleDropPackageStatement
        | OracleCreateTriggerStatement
        | DmlEventClause
        | OracleReferencingClause
        | CompoundTriggerStatement
        | TimingPointSection
        | OracleAlterTriggerStatement
        | AssignmentSegmentStatement
        | OracleIfThenStatement
        | OracleIfClause
        | OracleCaseExpression
        | OracleWhenClause
        | OracleElseClause
        | OracleNullStatement
        | OracleProcedureCallStatement
        | ForLoopStatement
        | WhileLoopStatement
        | OracleLoopStatement
        | ForallStatement
        | OracleOpenStatement
        | OracleOpenForStatement
        | OracleFetchStatement
        | OracleIntoClause
        | BulkCollectIntoClause
        | OracleExitStatement
        | OracleReturnStatement
        | OracleCreateUserStatement
        | OracleReturningClause
        | DatabaseLinkReference
        | OracleCreateDatabaseLinkStatement
        | OracleDropDatabaseLinkStatement
        | OracleAlterDatabaseLinkStatement
        | OracleCreateSynonymStatement
        | OracleDropSynonymStatement
        | OracleAlterSynonymStatement
        | OracleWithinGroupClause
        | OracleKeepClause
        | OracleListaggOverflowClause
        | OracleNamedArgument
        | OracleCreateTableStatement
        | OracleColumnDefinition
        | OracleSqlplusVariable
        | StartwithClause
        | OracleTableReference
        | OracleCreateViewStatement
        | OracleAlterIndexStatement
        | OracleAlterTableStatement
        | OracleAlterSessionStatement
        | JsonTableColumnDefinition
        | JsonTableColumnsClause
        | JsonTableFunctionContents
        | OracleMergeUpdateClause
        | OracleInsertStatement
        | OracleUpdateStatement
        | OracleDeleteStatement
        | OracleTransactionStatement
        | OracleValuesClause
        | OracleTableConstraint
        | OracleFunctionName
        | OracleOrderByClause
        | EngineType
        | PartitionSegment
        | DistributedBy
        | ListPartitionDefinition
        | RangePartitionDefinition
        | RangePartitionInterval
        | RollupSegment
        | DistributionSegment
        | IndexDefinition
        | LoadDataDesc
        | LoadLabelProperty
        | LoadLabelStatement
        | CreateRoutineLoadStatement
        | RoutineLoadProperties
        | RoutineLoadDataSourceProperties
        | StopRoutineLoadStatement
        | PauseRoutineLoadStatement
        | ResumeRoutineLoadStatement
        | InsertOverwriteStatement
        | AlterConnection
        | AlterConsumerGroupStatement
        | AlterCortexSearchServiceStatement
        | AlterSystemStatement
        | AlterTableAddColumn
        | AlterTableAlterColumn
        | AlterTableColumnStatement
        | AlterTableConstraintStatement
        | AlterTableDistributePartitionStatement
        | AlterTableDropColumn
        | AlterTableModifyColumn
        | AlterTableRenameColumn
        | AlterVirtualSchemaStatement
        | CloseSchemaStatement
        | ColumnDatatypeDefinition
        | ColumnReferenceList
        | ConnectByClause
        | ConnectionDefinition
        | ConsumerGroupParameter
        | CreateAdapterScript
        | CreateConnection
        | CreateConsumerGroupStatement
        | CreateScriptingLuaScript
        | CreateUdfScript
        | CreateVirtualSchemaStatement
        | CsvCols
        | DropConnectionStatement
        | DropConsumerGroupStatement
        | DropScriptStatement
        | EscapedIdentifier
        | ExplainVirtualStatement
        | ExportIntoClause
        | FbvCols
        | FileOpts
        | FlushStatisticsStatement
        | FunctionAssignment
        | FunctionBody
        | FunctionForLoop
        | FunctionIfBranch
        | FunctionReference
        | FunctionScriptTerminator
        | FunctionWhileLoop
        | GrantRevokeConnection
        | GrantRevokeConnectionRestricted
        | GrantRevokeImpersonation
        | GrantRevokeObjectPrivileges
        | GrantRevokeRoles
        | GrantRevokeSystemPrivileges
        | ImpersonateStatement
        | ImportColumns
        | ImportErrorDestination
        | ImportErrorsClause
        | ImportExportDbsrc
        | ImportFile
        | ImportFromClause
        | ImportScript
        | ImportStatement
        | KerberosAuth
        | KillStatement
        | LdapAuth
        | ObjectPrivilege
        | OpenSchemaStatement
        | OpenidAuth
        | PlusPriorInverse
        | PreferenceTerm
        | PreferringClause
        | PreloadStatement
        | RangeOperator
        | ReadOnlyClause
        | RecompressReorganizeStatement
        | RejectClause
        | ScriptContent
        | ScriptReference
        | SessionParameter
        | SystemParameter
        | SystemPrivilege
        | TableConstraintDefinition
        | TableContentDefinition
        | TableDistributionPartitionClause
        | TableLikeClause
        | TruncateAuditLogsStatement
        | UdfParamDotSyntax
        | ValuesClauseElements
        | ValuesInsertClause
        | ValuesRangeClause
        | ViewReference
        | WithInvalidForeignKeyClause
        | WithInvalidUniquePkClause
        | TupleElementAccess
        | MaterializeSize
        | AlterConnectionRotateKeys
        | AlterOwnerStatement
        | AlterRenameStatement
        | AlterSecretStatement
        | AlterSetClusterStatement
        | AlterSourceSinkSizeStatement
        | ComputeStatsStatement
        | CopyToStatement
        | CopyFromStatement
        | CreateClusterStatement
        | CreateClusterReplicaStatement
        | CreateConnectionStatement
        | CreateSecretStatement
        | CreateSinkKafkaStatement
        | CreateSourceKafkaStatement
        | CreateSourceLoadGeneratorStatement
        | CreateSourcePostgresStatement
        | CreateSourceWebhookStatement
        | AlterAuthorizationStatement
        | DenyStatement
        | GrantStatement
        | PermissionsSegment
        | RevokeStatement
        | SecurableSegment
        | ShowCreateStatement
        | ShowIndexesStatement
        | ShowMaterializedViewsStatement
        | BteqKeyWordSegment
        | BteqStatement
        | BteqFilePath
        | CollectStatUsingOptionClause
        | CollectStatisticsStatement
        | CreateTableOptionsStatement
        | DbccStatement
        | DatabaseStatement
        | FromInUpdateClause
        | SetQueryBandStatement
        | TdColumnAttributeConstraint
        | TdPartitioningLevel
        | TdTableConstraint
        | ColumnEncoding
        | ColumnSetSegment
        | CopyColumnOptions
        | CopyOptionsForColumns
        | CreateProjectionStatement
        | CreateTableLikeStatement
        | DiskQuotaSegment
        | DropProjectionStatement
        | EncodingType
        | KsafeSegment
        | NullCastingOperator
        | NullEqualsOperator
        | SchemaPrivilegesSegment
        | ShareReference
        | SegmentedbyClause
        | TimeseriesClauseStatement
        | TransactionalStatement
        | UserReference
        | WhereCurrentOfCursorSegment
        | WithinGroupClauseStatement
        | AlterXmlSchemaCollectionStatement
        | DropXmlSchemaCollectionStatement => return None,
    };

    Some(highlight)
}

/// Parse `source` with `linter` and produce LSP semantic tokens for it.
///
/// Returns an empty list if the source fails to parse.
pub fn semantic_tokens(
    linter: &Linter,
    source: &str,
    filename: Option<String>,
) -> Vec<SemanticToken> {
    let tables = Tables::default();
    match linter.parse_string(&tables, source, filename) {
        Ok(parsed) => parsed
            .tree
            .map(|tree| build_semantic_tokens(&tree, &parsed.source_str))
            .unwrap_or_default(),
        Err(e) => {
            eprintln!("Failed to parse for semantic tokens: {}", e.value);
            Vec::new()
        }
    }
}

/// Build delta-encoded LSP semantic tokens from a parsed `tree` over `source`.
pub(crate) fn build_semantic_tokens(tree: &ErasedSegment, source: &str) -> Vec<SemanticToken> {
    let line_index = LineIndex::new(source);
    let mut tokens: Vec<RawToken> = Vec::new();

    for segment in tree.get_raw_segments() {
        let Some(marker) = segment.get_position_marker() else {
            continue;
        };

        let range = marker.source_slice.clone();
        if range.is_empty() {
            continue;
        }
        let Some(text) = source.get(range.clone()) else {
            continue;
        };

        // A dollar-quoted function body is a single quoted literal in the CST.
        // Highlight the PL/pgSQL / SQL tokens inside it instead of colouring the
        // whole body as one string.
        if segment.get_type() == SyntaxKind::QuotedLiteral {
            if let Some((body, tag_len)) = split_dollar_quoted(text) {
                if looks_like_routine_body(body) {
                    push_dollar_body_tokens(
                        &line_index,
                        range.start,
                        tag_len,
                        text,
                        body,
                        &mut tokens,
                    );
                    continue;
                }
            }
        }

        let Some(highlight) = classify(segment.get_type()) else {
            continue;
        };
        let token_type = highlight.token_type();

        // The LSP wire format cannot represent a token spanning multiple lines,
        // so split block comments / multi-line strings into one token per line.
        line_index.split_lines(range.start, text, |line, start, length| {
            tokens.push(RawToken {
                line,
                start,
                length,
                token_type,
            });
        });
    }

    // The CST walk yields source order, but the multi-line split can interleave,
    // so re-sort before delta encoding.
    tokens.sort_by_key(|t| (t.line, t.start));

    let mut data = Vec::with_capacity(tokens.len());
    let mut prev_line = 0;
    let mut prev_start = 0;
    for token in tokens {
        let delta_line = token.line - prev_line;
        let delta_start = if delta_line == 0 {
            token.start - prev_start
        } else {
            token.start
        };
        data.push(SemanticToken {
            delta_line,
            delta_start,
            length: token.length,
            token_type: token.token_type,
            token_modifiers_bitset: 0,
        });
        prev_line = token.line;
        prev_start = token.start;
    }

    data
}

/// Split a dollar-quoted literal into its body and the length of one delimiter.
///
/// Returns `None` for ordinary quoted strings and for malformed literals.
fn split_dollar_quoted(text: &str) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'$') {
        return None;
    }

    let mut i = 1;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'$' {
        return None;
    }

    let tag_len = i + 1;
    if text.len() < tag_len * 2 || text[..tag_len] != text[text.len() - tag_len..] {
        return None;
    }

    Some((&text[tag_len..text.len() - tag_len], tag_len))
}

/// Decide whether a dollar-quoted body looks like a routine body rather than a
/// plain string literal, so we do not colour ordinary data as SQL.
fn looks_like_routine_body(body: &str) -> bool {
    const MARKERS: &[&str] = &[
        "BEGIN",
        "DECLARE",
        "RETURN",
        "PERFORM",
        "RAISE",
        "LOOP",
        "EXCEPTION",
        "SELECT",
        "INSERT",
        "UPDATE",
        "DELETE",
        "WITH",
        "EXECUTE",
        "CASE",
    ];

    body.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .take(64)
        .any(|word| {
            MARKERS
                .iter()
                .any(|marker| word.eq_ignore_ascii_case(marker))
        })
}

fn push_dollar_body_tokens(
    line_index: &LineIndex,
    literal_start: usize,
    tag_len: usize,
    literal: &str,
    body: &str,
    tokens: &mut Vec<RawToken>,
) {
    let string_type = Highlight::String.token_type();

    // Keep the `$tag$` delimiters coloured as strings.
    if let Some(opening) = literal.get(..tag_len) {
        line_index.split_lines(literal_start, opening, |line, start, length| {
            tokens.push(RawToken {
                line,
                start,
                length,
                token_type: string_type,
            });
        });
    }
    let closing_start = literal_start + literal.len() - tag_len;
    if let Some(closing) = literal.get(literal.len() - tag_len..) {
        line_index.split_lines(closing_start, closing, |line, start, length| {
            tokens.push(RawToken {
                line,
                start,
                length,
                token_type: string_type,
            });
        });
    }

    let body_start = literal_start + tag_len;
    for token in highlight_tokens(body) {
        let Some(piece) = body.get(token.start..token.end) else {
            continue;
        };
        if piece.is_empty() {
            continue;
        }
        let token_type = body_highlight(token.kind).token_type();
        line_index.split_lines(body_start + token.start, piece, |line, start, length| {
            tokens.push(RawToken {
                line,
                start,
                length,
                token_type,
            });
        });
    }
}

fn body_highlight(kind: BodyTokenKind) -> Highlight {
    match kind {
        BodyTokenKind::Keyword => Highlight::Keyword,
        BodyTokenKind::Type => Highlight::Type,
        BodyTokenKind::Number => Highlight::Number,
        BodyTokenKind::String => Highlight::String,
        BodyTokenKind::Comment => Highlight::Comment,
        BodyTokenKind::Operator => Highlight::Operator,
        BodyTokenKind::Variable => Highlight::Variable,
    }
}

/// A token before delta encoding: absolute line + UTF-16 start column + length.
struct RawToken {
    line: u32,
    start: u32,
    length: u32,
    token_type: u32,
}

/// Maps byte offsets in the source to LSP `(line, character)` positions, where
/// `character` is counted in UTF-16 code units (the LSP default encoding).
struct LineIndex<'a> {
    source: &'a str,
    /// Byte offset of the start of each line.
    line_starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    fn new(source: &'a str) -> Self {
        let mut line_starts = vec![0];
        for (offset, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                line_starts.push(offset + 1);
            }
        }
        Self {
            source,
            line_starts,
        }
    }

    /// Resolve a byte offset to `(line, utf16_column)`.
    fn position(&self, offset: usize) -> (u32, u32) {
        let line = match self.line_starts.binary_search(&offset) {
            Ok(line) => line,
            Err(next) => next - 1,
        };
        let line_start = self.line_starts[line];
        let column = self.source.get(line_start..offset).map_or(0, utf16_len);
        (line as u32, column)
    }

    /// Split `text` (which starts at byte `start` in the source) into one entry
    /// per line, invoking `emit(line, start_col, len)` with UTF-16 columns and
    /// lengths. Trailing newline / carriage-return characters are excluded.
    fn split_lines(&self, start: usize, text: &str, mut emit: impl FnMut(u32, u32, u32)) {
        let mut offset = start;
        for piece in text.split_inclusive('\n') {
            // Strip the line terminator (`\n`, and a preceding `\r` if present).
            let content = piece.strip_suffix('\n').unwrap_or(piece);
            let content = content.strip_suffix('\r').unwrap_or(content);
            if !content.is_empty() {
                let (line, column) = self.position(offset);
                emit(line, column, utf16_len(content));
            }
            offset += piece.len();
        }
    }
}

/// Count the number of UTF-16 code units in `text`.
fn utf16_len(text: &str) -> u32 {
    text.chars().map(|c| c.len_utf16() as u32).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqruff_lib::core::config::FluffConfig;

    fn linter() -> Linter {
        let config = FluffConfig::from_source("[sqruff]\ndialect = ansi\n", None);
        Linter::new(config, None, None, false).unwrap()
    }

    /// Decode the delta-encoded wire format back into absolute
    /// `(line, start, length, token_type)` tuples for readable assertions.
    fn decode(tokens: &[SemanticToken]) -> Vec<(u32, u32, u32, u32)> {
        let mut line = 0;
        let mut start = 0;
        let mut out = Vec::new();
        for token in tokens {
            if token.delta_line == 0 {
                start += token.delta_start;
            } else {
                line += token.delta_line;
                start = token.delta_start;
            }
            out.push((line, start, token.length, token.token_type));
        }
        out
    }

    fn tokens(sql: &str) -> Vec<(u32, u32, u32, u32)> {
        decode(&semantic_tokens(&linter(), sql, None))
    }

    #[test]
    fn highlights_plpgsql_body_inside_dollar_quotes() {
        let src = "CREATE OR REPLACE FUNCTION f() RETURNS void LANGUAGE plpgsql AS $function$\nBEGIN\n  PERFORM 1;\n  IF NOT EXISTS (SELECT 1 FROM t) THEN\n    RAISE EXCEPTION 'x';\n  END IF;\nEND\n$function$;";
        let config = FluffConfig::from_source("[sqruff]\ndialect = postgres\n", None);
        let linter = Linter::new(config, None, None, false).unwrap();
        let decoded = decode(&semantic_tokens(&linter, src, None));
        let lines: Vec<&str> = src.lines().collect();
        let text = |line: u32, start: u32, len: u32| -> String {
            lines[line as usize][start as usize..(start + len) as usize].to_string()
        };

        let kw = Highlight::Keyword.token_type();
        let string = Highlight::String.token_type();
        let comment = Highlight::Comment.token_type();

        let keyword_texts: Vec<String> = decoded
            .iter()
            .filter(|&&(_, _, _, ty)| ty == kw)
            .map(|&(line, start, len, _)| text(line, start, len))
            .collect();
        for expected in [
            "BEGIN", "PERFORM", "IF", "NOT", "EXISTS", "SELECT", "FROM", "THEN", "RAISE", "END",
        ] {
            assert!(
                keyword_texts.iter().any(|word| word == expected),
                "expected {expected} to be highlighted as a keyword, got {keyword_texts:?}"
            );
        }

        // The body must no longer be one giant string token.
        let body_strings: Vec<String> = decoded
            .iter()
            .filter(|&&(_, _, _, ty)| ty == string)
            .map(|&(line, start, len, _)| text(line, start, len))
            .filter(|token| token.contains("PERFORM") || token.contains("RAISE"))
            .collect();
        assert!(
            body_strings.is_empty(),
            "body lines still coloured as strings: {body_strings:?}"
        );

        // String literals inside the body keep their string colour.
        assert!(
            decoded
                .iter()
                .any(|&(line, start, len, ty)| { ty == string && text(line, start, len) == "'x'" })
        );
        assert!(decoded.iter().all(|&(_, _, _, ty)| ty != comment));
    }

    #[test]
    fn highlights_keywords_identifiers_and_literals() {
        // SELECT a, 1, 'x' FROM t
        let decoded = tokens("SELECT a, 1, 'x' FROM t");
        let kw = Highlight::Keyword.token_type();
        let var = Highlight::Variable.token_type();
        let num = Highlight::Number.token_type();
        let string = Highlight::String.token_type();

        assert_eq!(
            decoded,
            vec![
                (0, 0, 6, kw),      // SELECT
                (0, 7, 1, var),     // a
                (0, 10, 1, num),    // 1
                (0, 13, 3, string), // 'x'
                (0, 17, 4, kw),     // FROM
                (0, 22, 1, var),    // t
            ]
        );
    }

    #[test]
    fn highlights_character_set_names_as_types() {
        assert_eq!(classify(SyntaxKind::CharacterSet), Some(Highlight::Type));
    }

    #[test]
    fn skips_whitespace_and_punctuation() {
        // Commas / whitespace must not produce tokens.
        let decoded = tokens("SELECT a, b");
        assert!(decoded.iter().all(|&(_, _, len, _)| len > 0));
        // SELECT, a, b => exactly three tokens.
        assert_eq!(decoded.len(), 3);
    }

    #[test]
    fn splits_block_comment_across_lines() {
        let decoded = tokens("SELECT 1 /* line one\nline two */ FROM t");
        let comment = Highlight::Comment.token_type();
        let comment_tokens: Vec<_> = decoded
            .iter()
            .filter(|&&(_, _, _, ty)| ty == comment)
            .collect();
        // The block comment spans two lines => two comment tokens, one per line.
        assert_eq!(comment_tokens.len(), 2);
        assert_eq!(comment_tokens[0].0, 0);
        assert_eq!(comment_tokens[1].0, 1);
    }

    #[test]
    fn utf16_columns_after_non_ascii() {
        // A non-ASCII char in a string shifts later columns; ensure we count
        // UTF-16 code units, not bytes.
        let sql = "SELECT 'é' AS a";
        let decoded = tokens(sql);
        let var = Highlight::Variable.token_type();
        // `a` is the alias identifier; in UTF-16 it sits at column 14.
        // S E L E C T _ ' é ' _ A S _ a
        // 0 1 2 3 4 5 6 7 8 9 ...
        let alias = decoded
            .iter()
            .rev()
            .find(|&&(_, _, _, ty)| ty == var)
            .unwrap();
        assert_eq!(alias.1, 14);
    }

    #[test]
    fn handles_crlf_with_multibyte_chinese_characters() {
        // With CRLF line endings, `parse_string` normalises `\r\n` to `\n`,
        // shifting byte offsets relative to the raw source. Slicing the raw
        // source with normalised offsets panics when an offset lands inside a
        // multi-byte UTF-8 character like '逻'.
        let sql = "SELECT 1;\r\n-- 测试逻辑\r\nSELECT '逻辑' AS alias_name;\r\n";
        let decoded = tokens(sql);
        let var = Highlight::Variable.token_type();
        let alias = decoded
            .iter()
            .rev()
            .find(|&&(_, _, _, ty)| ty == var)
            .unwrap();
        // Line 2: "SELECT '逻辑' AS alias_name"
        // S E L E C T _ ' 逻 辑 ' _ A S _ a
        // 0 1 2 3 4 5 6 7 8  9  10 11 12 13 14 15
        assert_eq!((alias.0, alias.1, alias.2), (2, 15, 10));
    }

    #[test]
    fn handles_postgres_crlf_with_chinese_and_dollar_quotes() {
        let config = FluffConfig::from_source("[sqruff]\ndialect = postgres\n", None);
        let pg_linter = Linter::new(config, None, None, false).unwrap();
        let sql = "-- 核心业务逻辑\r\nCREATE OR REPLACE FUNCTION demo()\r\nRETURNS void\r\nLANGUAGE plpgsql\r\nAS $function$\r\nBEGIN\r\n  -- 中文注释逻辑\r\n  PERFORM 1;\r\nEND\r\n$function$;\r\n";
        let decoded = decode(&semantic_tokens(&pg_linter, sql, None));
        assert!(!decoded.is_empty());
        // Line 1 starts with "CREATE" at column 0, length 6.
        let kw = Highlight::Keyword.token_type();
        assert!(decoded.contains(&(1, 0, 6, kw)));
    }
}
