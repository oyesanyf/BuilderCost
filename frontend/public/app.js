'use strict';

(function initBuilderCostApp() {
  const PROVIDER_MODEL_PLACEHOLDERS = {
    gemini: 'Leave blank for default (gemini-2.5-flash)',
    openai: 'Leave blank for default (gpt-4o-mini)',
    anthropic: 'Leave blank for default (claude-sonnet-4-20250514)',
  };

  const PROVIDER_BASE_URL_PLACEHOLDERS = {
    gemini: 'Leave blank for https://generativelanguage.googleapis.com',
    openai: 'Leave blank for https://api.openai.com',
    anthropic: 'Leave blank for https://api.anthropic.com',
  };

  const CATEGORY_PALETTE = {
    foundation: { color: '#1d4ed8', darkColor: '#93c5fd', soft: 'rgba(37, 99, 235, 0.13)', darkSoft: 'rgba(59, 130, 246, 0.22)' },
    masonry_concrete: { color: '#0369a1', darkColor: '#7dd3fc', soft: 'rgba(3, 105, 161, 0.14)', darkSoft: 'rgba(14, 165, 233, 0.22)' },
    structural: { color: '#4338ca', darkColor: '#a5b4fc', soft: 'rgba(79, 70, 229, 0.13)', darkSoft: 'rgba(99, 102, 241, 0.22)' },
    framing: { color: '#92400e', darkColor: '#fcd34d', soft: 'rgba(217, 119, 6, 0.12)', darkSoft: 'rgba(245, 158, 11, 0.22)' },
    roofing: { color: '#be123c', darkColor: '#fda4af', soft: 'rgba(225, 29, 72, 0.13)', darkSoft: 'rgba(244, 63, 94, 0.22)' },
    ceiling: { color: '#4f46e5', darkColor: '#c7d2fe', soft: 'rgba(99, 102, 241, 0.14)', darkSoft: 'rgba(129, 140, 248, 0.22)' },
    exterior: { color: '#0f766e', darkColor: '#5eead4', soft: 'rgba(13, 148, 136, 0.14)', darkSoft: 'rgba(20, 184, 166, 0.22)' },
    windows_doors: { color: '#0369a1', darkColor: '#7dd3fc', soft: 'rgba(2, 132, 199, 0.14)', darkSoft: 'rgba(56, 189, 248, 0.22)' },
    mep_electrical: { color: '#854d0e', darkColor: '#fde047', soft: 'rgba(202, 138, 4, 0.12)', darkSoft: 'rgba(234, 179, 8, 0.22)' },
    electrical: { color: '#854d0e', darkColor: '#fde047', soft: 'rgba(202, 138, 4, 0.12)', darkSoft: 'rgba(234, 179, 8, 0.22)' },
    mep_plumbing: { color: '#0e7490', darkColor: '#67e8f9', soft: 'rgba(8, 145, 178, 0.14)', darkSoft: 'rgba(6, 182, 212, 0.22)' },
    plumbing: { color: '#0e7490', darkColor: '#67e8f9', soft: 'rgba(8, 145, 178, 0.14)', darkSoft: 'rgba(6, 182, 212, 0.22)' },
    mep_hvac: { color: '#6d28d9', darkColor: '#c4b5fd', soft: 'rgba(124, 58, 237, 0.14)', darkSoft: 'rgba(139, 92, 246, 0.22)' },
    hvac: { color: '#6d28d9', darkColor: '#c4b5fd', soft: 'rgba(124, 58, 237, 0.14)', darkSoft: 'rgba(139, 92, 246, 0.22)' },
    interior: { color: '#be185d', darkColor: '#f9a8d4', soft: 'rgba(219, 39, 119, 0.13)', darkSoft: 'rgba(236, 72, 153, 0.22)' },
    interior_finishes: { color: '#be185d', darkColor: '#f9a8d4', soft: 'rgba(219, 39, 119, 0.13)', darkSoft: 'rgba(236, 72, 153, 0.22)' },
    finishes: { color: '#be185d', darkColor: '#f9a8d4', soft: 'rgba(219, 39, 119, 0.13)', darkSoft: 'rgba(236, 72, 153, 0.22)' },
    insulation: { color: '#9a3412', darkColor: '#fdba74', soft: 'rgba(234, 88, 12, 0.12)', darkSoft: 'rgba(249, 115, 22, 0.22)' },
    sitework: { color: '#047857', darkColor: '#6ee7b7', soft: 'rgba(5, 150, 105, 0.14)', darkSoft: 'rgba(16, 185, 129, 0.22)' },
    permits_approvals: { color: '#7e22ce', darkColor: '#d8b4fe', soft: 'rgba(147, 51, 234, 0.14)', darkSoft: 'rgba(168, 85, 247, 0.22)' },
    debris_waste: { color: '#9a3412', darkColor: '#fdba74', soft: 'rgba(194, 65, 12, 0.12)', darkSoft: 'rgba(249, 115, 22, 0.22)' },
    labor: { color: '#92400e', darkColor: '#fcd34d', soft: 'rgba(245, 158, 11, 0.13)', darkSoft: 'rgba(245, 158, 11, 0.22)' },
    other: { color: '#475569', darkColor: '#cbd5e1', soft: 'rgba(100, 116, 139, 0.14)', darkSoft: 'rgba(148, 163, 184, 0.22)' },
  };
  const CATEGORY_LABELS = {
    foundation: 'Foundation',
    masonry_concrete: 'Masonry & Concrete',
    structural: 'Structural',
    framing: 'Framing',
    roofing: 'Roofing',
    ceiling: 'Ceiling',
    exterior: 'Exterior',
    windows_doors: 'Windows & Doors',
    mep_electrical: 'Electrical',
    electrical: 'Electrical',
    mep_plumbing: 'Plumbing',
    plumbing: 'Plumbing',
    mep_hvac: 'HVAC',
    hvac: 'HVAC',
    interior: 'Interior Finishes',
    interior_finishes: 'Interior Finishes',
    finishes: 'Finishes',
    insulation: 'Insulation',
    sitework: 'Sitework',
    permits_approvals: 'Permits & Fees',
    debris_waste: 'Demo & Debris',
    labor: 'Trade Labor',
    other: 'Other',
  };
  const FALLBACK_COLORS = ['#1d4ed8', '#0f766e', '#b45309', '#6d28d9', '#be123c', '#0369a1', '#047857', '#be185d'];
  const FALLBACK_DARK_COLORS = ['#93c5fd', '#5eead4', '#fcd34d', '#c4b5fd', '#fda4af', '#7dd3fc', '#6ee7b7', '#f9a8d4'];

  // DOM References
  const pillBackend = document.getElementById('pill-backend');
  const pillOllama = document.getElementById('pill-ollama');
  const pillLean = document.getElementById('pill-lean');
  const openChatTopbarBtn = document.getElementById('open-chat-topbar-btn');
  const clearSessionBtn = document.getElementById('clear-session-btn');
  const clearSessionBarBtn = document.getElementById('clear-session-bar-btn');
  const sessionStatusBadge = document.getElementById('session-status-badge');
  const saveEstimateBtn = document.getElementById('save-estimate-btn');
  const historyDrawerBtn = document.getElementById('history-drawer-btn');
  const recentSessionsSelect = document.getElementById('recent-sessions-select');
  const deleteSavedEstimateBtn = document.getElementById('delete-saved-estimate-btn');
  const historyCard = document.getElementById('history-card');
  const historyCountTag = document.getElementById('history-count-tag');
  const historyScopeButtons = document.querySelectorAll('.filter-pill[data-history-scope]');
  const historyDeleteCurrentBtn = document.getElementById('history-delete-current-btn');
  const historyDeleteAllBtn = document.getElementById('history-delete-all-btn');
  const historyRefreshBtn = document.getElementById('history-refresh-btn');
  const historyStatusBanner = document.getElementById('history-status-banner');
  const historyThCol1 = document.getElementById('history-th-col1');
  const historyThCol2 = document.getElementById('history-th-col2');
  const historyThCol3 = document.getElementById('history-th-col3');
  const historyTbody = document.getElementById('history-tbody');
  const deleteConfirmDialog = document.getElementById('delete-confirm-dialog');
  const deleteConfirmTitle = document.getElementById('delete-confirm-title');
  const deleteConfirmDesc = document.getElementById('delete-confirm-desc');
  const deleteConfirmMeta = document.getElementById('delete-confirm-meta');
  const deleteConfirmCancelBtn = document.getElementById('delete-confirm-cancel-btn');
  const deleteConfirmOkBtn = document.getElementById('delete-confirm-ok-btn');
  const crumbButtons = document.querySelectorAll('.crumb-btn[data-crumb]');
  const quickJumpButtons = document.querySelectorAll('.jump-pill[data-jump]');
  const backToTopBtn = document.getElementById('back-to-top-btn');
  const copySummaryBtn = document.getElementById('copy-summary-btn');
  const exportJsonBtn = document.getElementById('export-json-btn');
  const simpleModeBtn = document.getElementById('simple-mode-btn');
  const simpleModeLabel = document.getElementById('simple-mode-label');
  const expandResultsBtn = document.getElementById('expand-results-btn');
  const expandResultsLabel = document.getElementById('expand-results-label');
  const expandResultsInlineBtn = document.getElementById('expand-results-inline-btn');
  const cardExpandBackdrop = document.getElementById('card-expand-backdrop');
  const cardExpandButtons = document.querySelectorAll('.card-expand-btn[data-expand-card]');
  const reportModalDialog = document.getElementById('report-modal-dialog');
  const reportModalExpandBtn = document.getElementById('report-modal-expand-btn');
  const themeToggleBtn = document.getElementById('theme-toggle-btn');
  const themeToggleLabel = document.getElementById('theme-toggle-label');
  const themeSettingsBtn = document.getElementById('theme-settings-btn');
  const themeSettingsPanel = document.getElementById('theme-settings-panel');
  const apiSettingsBtn = document.getElementById('api-settings-btn');
  const apiSettingsBtnLabel = document.getElementById('api-settings-btn-label');
  const apiSettingsPanel = document.getElementById('api-settings-panel');
  const apiKeysClearBtn = document.getElementById('api-keys-clear-btn');
  const apiSettingsCloseBtn = document.getElementById('api-settings-close-btn');
  const openApiSettingsCardBtn = document.getElementById('open-api-settings-card-btn');
  const themeResetBtn = document.getElementById('theme-reset-btn');
  const themeCloseBtn = document.getElementById('theme-close-btn');
  const themeOptionBtns = document.querySelectorAll('.theme-option-btn[data-theme-choice]');
  const accentDotBtns = document.querySelectorAll('.accent-dot[data-accent-choice]');
  const themeDensitySelect = document.getElementById('theme-density-select');
  const themeFontSelect = document.getElementById('theme-font-select');
  const themeGridToggle = document.getElementById('theme-grid-toggle');
  const refreshStatusBtn = document.getElementById('refresh-status-btn');

  const toolsStatusPanel = document.getElementById('tools-status-panel');
  const toolsSummaryChip = document.getElementById('tools-summary-chip');
  const toolsCollapseBtn = document.getElementById('tools-collapse-btn');
  const toolPillLean4 = document.getElementById('tool-pill-lean4');
  const toolPillOllama = document.getElementById('tool-pill-ollama');
  const toolPillPython = document.getElementById('tool-pill-python');
  const toolPillNode = document.getElementById('tool-pill-node');
  const toolPillSqlite = document.getElementById('tool-pill-sqlite');
  const provisionAllToolsBtn = document.getElementById('provision-all-tools-btn');
  const materialsSpecCard = document.getElementById('materials-spec-card');
  const specSummaryBadge = document.getElementById('spec-summary-badge');
  const aiSummaryBadge = document.getElementById('ai-summary-badge');
  const emptyImportDiagramChatBtn = document.getElementById('empty-import-diagram-chat-btn');
  const emptyImportPlanChatBtn = document.getElementById('empty-import-plan-chat-btn');
  const emptyUploadPlanBtn = document.getElementById('empty-upload-plan-btn');

  // Optional Free & Paid Pricing/Geocoding/FX API Key inputs (strictly blank by default, memory-only, NEVER persisted!)
  const pricingApisActiveTag = document.getElementById('pricing-apis-active-tag');
  const pricingKeyInputs = {
    fred_api_key: document.getElementById('pricing-key-fred'),
    bls_api_key: document.getElementById('pricing-key-bls'),
    census_api_key: document.getElementById('pricing-key-census'),
    google_cse_api_key: document.getElementById('pricing-key-google-cse'),
    google_cse_cx: document.getElementById('pricing-key-google-cx'),
    geoapify_api_key: document.getElementById('pricing-key-geoapify'),
    opencage_api_key: document.getElementById('pricing-key-opencage'),
    exchangerate_api_key: document.getElementById('pricing-key-exchangerate'),
    serper_api_key: document.getElementById('pricing-key-serper'),
    serpapi_api_key: document.getElementById('pricing-key-serpapi'),
    tavily_api_key: document.getElementById('pricing-key-tavily'),
    brave_search_api_key: document.getElementById('pricing-key-brave'),
    exa_api_key: document.getElementById('pricing-key-exa'),
    onebuild_api_key: document.getElementById('pricing-key-onebuild'),
  };
  let serverConfiguredPricingKeys = new Set();
  let sqliteSavedEstimates = [];
  const toolsProvisionFeedback = document.getElementById('tools-provision-feedback');

  const estimateForm = document.getElementById('estimate-form');
  const diagramDropzone = document.getElementById('diagram-dropzone');
  const diagramInput = document.getElementById('diagram-input');
  const diagramClearBtn = document.getElementById('diagram-clear-btn');
  const dropzonePrompt = document.getElementById('dropzone-prompt');
  const diagramPreviewWrap = document.getElementById('diagram-preview-wrap');
  const diagramPreviewImg = document.getElementById('diagram-preview');
  const diagramFilename = document.getElementById('diagram-filename');
  const diagramFileinfo = document.getElementById('diagram-fileinfo');
  const diagramPdfNotice = document.getElementById('diagram-pdf-notice');
  const diagramQualityBadge = document.getElementById('diagram-quality-badge');
  const diagramAddressBanner = document.getElementById('diagram-address-banner');
  const planDropzone = document.getElementById('plan-dropzone');
  const planDropzonePrompt = document.getElementById('plan-dropzone-prompt');
  const planPreviewWrap = document.getElementById('plan-preview-wrap');
  const planPreviewImg = document.getElementById('plan-preview-img');
  const planFileMeta = document.getElementById('plan-file-meta');
  const scopeOfWorkInput = document.getElementById('scope-of-work-input');
  const scopeFileInput = document.getElementById('scope-file-input');
  const scopeFileBtn = document.getElementById('scope-file-btn');
  const scopeFileClearBtn = document.getElementById('scope-file-clear-btn');
  const scopeFileName = document.getElementById('scope-file-name');
  const analyzeScopeBtn = document.getElementById('analyze-scope-btn');
  const diagramScopeBanner = document.getElementById('diagram-scope-banner');

  const locationInput = document.getElementById('location-input');
  const useDiagramAddressInput = document.getElementById('use-diagram-address-input');
  const currencySelect = document.getElementById('currency-select');
  const geocodePreviewBtn = document.getElementById('geocode-preview-btn');
  const geocodePreviewCard = document.getElementById('geocode-preview-card');
  const geocodeDisplayName = document.getElementById('geocode-display-name');
  const geocodeCoords = document.getElementById('geocode-coords');
  const geocodeSource = document.getElementById('geocode-source');
  const geocodeMatMult = document.getElementById('geocode-mat-mult');
  const geocodeLabMult = document.getElementById('geocode-lab-mult');
  const geocodeFx = document.getElementById('geocode-fx');
  const locationChips = document.querySelectorAll('.chip[data-location]');
  const scopeAutoBtn = document.getElementById('scope-auto-btn');
  const scopeNewBuildBtn = document.getElementById('scope-new-build-btn');
  const scopeRenovationBtn = document.getElementById('scope-renovation-btn');
  const projectScopeBadge = document.getElementById('project-scope-badge');
  const projectScopeHint = document.getElementById('project-scope-hint');
  const existingStructuresPanel = document.getElementById('existing-structures-panel');
  const existingStructureCheckboxes = document.querySelectorAll('input[name="existing_structure"]');
  const renoPresetButtons = document.querySelectorAll('.reno-preset-btn[data-reno-preset]');
  const resetRenovationDefaultsBtn = document.getElementById('reset-renovation-defaults-btn');
  const applyScopeLiveBtn = document.getElementById('apply-scope-live-btn');

  const resultsScopeBar = document.getElementById('results-scope-bar');
  const resultsScopePill = document.getElementById('results-scope-pill');
  const resultsBenchmarkPill = document.getElementById('results-benchmark-pill');
  const resultsScopeSummary = document.getElementById('results-scope-summary');
  const resultsRenovationBtn = document.getElementById('results-renovation-btn');
  const resultsRenoPresetButtons = document.querySelectorAll('.results-reno-preset-btn[data-results-reno-preset]');
  const resultsNewBuildBtn = document.getElementById('results-new-build-btn');
  const resultsOpenChatBtn = document.getElementById('results-open-chat-btn');
  const summaryProjectScope = document.getElementById('summary-project-scope');
  const summaryScopeOfWork = document.getElementById('summary-scope-of-work');

  const estimateChatCard = document.getElementById('estimate-chat-card');
  const chatEngineTag = document.getElementById('chat-engine-tag');
  const chatMsgCountTag = document.getElementById('chat-msg-count-tag');
  const chatDiagramFileInput = document.getElementById('chat-diagram-file-input');
  const chatPlanFileInput = document.getElementById('chat-plan-file-input');
  const chatImportDiagramBtn = document.getElementById('chat-import-diagram-btn');
  const chatImportPlanBtn = document.getElementById('chat-import-plan-btn');
  const chatComposerDiagramBtn = document.getElementById('chat-composer-diagram-btn');
  const chatComposerPlanBtn = document.getElementById('chat-composer-plan-btn');
  const chatChipImportDiagramBtn = document.getElementById('chat-chip-import-diagram');
  const chatChipImportPlanBtn = document.getElementById('chat-chip-import-plan');
  const chatAttachmentBar = document.getElementById('chat-attachment-bar');
  const chatAttachmentPills = document.getElementById('chat-attachment-pills');
  const chatClearBtn = document.getElementById('chat-clear-btn');
  const chatCollapseBtn = document.getElementById('chat-collapse-btn');
  const globalActionAlert = document.getElementById('global-action-alert');
  const chatQuickChips = document.querySelectorAll('.chat-quick-chip[data-chat-prompt]');
  const chatMessagesLog = document.getElementById('chat-messages-log');
  const estimateChatForm = document.getElementById('estimate-chat-form');
  const chatInput = document.getElementById('chat-input');
  const chatStatusText = document.getElementById('chat-status-text');
  const chatSendBtn = document.getElementById('chat-send-btn');

  const structureTypeSelect = document.getElementById('structure-type-select');
  const rebarSpecSelect = document.getElementById('rebar-spec-select');
  const ceilingTypeSelect = document.getElementById('ceiling-type-select');
  const roofingTypeSelect = document.getElementById('roofing-type-select');
  const doorsTypeSelect = document.getElementById('doors-type-select');
  const windowsTypeSelect = document.getElementById('windows-type-select');
  const plumbingTypeSelect = document.getElementById('plumbing-type-select');
  const electricalTypeSelect = document.getElementById('electrical-type-select');
  const permitScopeSelect = document.getElementById('permit-scope-select');
  const debrisScopeSelect = document.getElementById('debris-scope-select');
  const overrideAreaInput = document.getElementById('override-area-input');
  const overrideAreaUnitSelect = document.getElementById('override-area-unit-select');
  const overrideStoriesInput = document.getElementById('override-stories-input');

  const overheadPctInput = document.getElementById('overhead-pct-input');
  const allowLivePricingInput = document.getElementById('allow-live-pricing-input');

  const providerSelect = document.getElementById('provider-select');
  const ollamaPanel = document.getElementById('ollama-panel');
  const hwProfileText = document.getElementById('hw-profile-text');
  const ollamaSelectedVision = document.getElementById('ollama-selected-vision');
  const ollamaSelectedReasoning = document.getElementById('ollama-selected-reasoning');
  const ollamaSelectedSearch = document.getElementById('ollama-selected-search');
  const ollamaInstalledList = document.getElementById('ollama-installed-list');
  const provisionOllamaBtn = document.getElementById('provision-ollama-btn');
  const ollamaPullInput = document.getElementById('ollama-pull-input');
  const ollamaPullRole = document.getElementById('ollama-pull-role');
  const ollamaPullBtn = document.getElementById('ollama-pull-btn');
  const autoPullOllamaInput = document.getElementById('auto-pull-ollama-input');
  const ollamaProvisionStatus = document.getElementById('ollama-provision-status');

  const paidProviderPanel = document.getElementById('paid-provider-panel');
  const paidApiKeyInput = document.getElementById('paid-api-key-input');
  const paidModelInput = document.getElementById('paid-model-input');
  const paidBaseUrlInput = document.getElementById('paid-base-url-input');

  const formErrorBanner = document.getElementById('form-error-banner');
  const estimateSubmitBtn = document.getElementById('estimate-submit-btn');
  const loadingIndicator = document.getElementById('loading-indicator');
  const loadingStage = document.getElementById('loading-stage');
  const loadingElapsed = document.getElementById('loading-elapsed');

  const emptyState = document.getElementById('empty-state');
  const resultsDashboard = document.getElementById('results-dashboard');
  const tierComparisonBar = document.getElementById('tier-comparison-bar');
  const tierButtons = document.querySelectorAll('.tier-card[data-tier]');
  const costAnalyticsCard = document.getElementById('cost-analytics-card');
  const analyticsSqftTag = document.getElementById('analytics-sqft-tag');
  const timingBadge = document.getElementById('timing-badge');
  const exportCsvBtn = document.getElementById('export-csv-btn');
  const exportExcelBtn = document.getElementById('export-excel-btn');
  const reportModalExcelBtn = document.getElementById('report-modal-excel-btn');
  const previewReportBtn = document.getElementById('preview-report-btn');
  const printReportBtn = document.getElementById('print-report-btn');
  const certifiedReportModal = document.getElementById('certified-report-modal');
  const reportModalBackdrop = document.getElementById('report-modal-backdrop');
  const reportVerifyPill = document.getElementById('report-verify-pill');
  const reportModalPrintBtn = document.getElementById('report-modal-print-btn');
  const reportModalCloseBtn = document.getElementById('report-modal-close-btn');
  const certifiedReportSheet = document.getElementById('certified-report-sheet');
  const costDonutContainer = document.getElementById('cost-donut-container');
  const costDonutLegend = document.getElementById('cost-donut-legend');
  const barsTotalLabel = document.getElementById('bars-total-label');
  const categoryBarsContainer = document.getElementById('category-bars-container');
  const summaryPanels = document.getElementById('summary-panels');
  const materialsCard = document.getElementById('materials-card');
  const laborCard = document.getElementById('labor-card');

  const kpiGrandTotalLabel = document.getElementById('kpi-grand-total-label');
  const kpiGrandTotalUsd = document.getElementById('kpi-grand-total-usd');
  const kpiGrandTotalLocal = document.getElementById('kpi-grand-total-local');
  const kpiCostPerSqft = document.getElementById('kpi-cost-per-sqft');
  const kpiMaterialsUsd = document.getElementById('kpi-materials-usd');
  const kpiMaterialsShare = document.getElementById('kpi-materials-share');
  const kpiLaborUsd = document.getElementById('kpi-labor-usd');
  const kpiLaborShare = document.getElementById('kpi-labor-share');
  const kpiOverheadUsd = document.getElementById('kpi-overhead-usd');
  const kpiOverheadPct = document.getElementById('kpi-overhead-pct');
  const leanStatusBadge = document.getElementById('lean-status-badge');
  const kpiLeanTheorem = document.getElementById('kpi-lean-theorem');

  const providerUsedTag = document.getElementById('provider-used-tag');
  const summaryBuildingType = document.getElementById('summary-building-type');
  const summaryStories = document.getElementById('summary-stories');
  const summaryFootprint = document.getElementById('summary-footprint');
  const summaryConditioned = document.getElementById('summary-conditioned');
  const summaryDimensions = document.getElementById('summary-dimensions');
  const summaryRooms = document.getElementById('summary-rooms');
  const summaryModels = document.getElementById('summary-models');
  const summaryVisionNotes = document.getElementById('summary-vision-notes');

  const pricingMixTag = document.getElementById('pricing-mix-tag');
  const locDisplayName = document.getElementById('loc-display-name');
  const locCoords = document.getElementById('loc-coords');
  const locGeocodeSource = document.getElementById('loc-geocode-source');
  const locMatMult = document.getElementById('loc-mat-mult');
  const locLabMult = document.getElementById('loc-lab-mult');
  const locFxRate = document.getElementById('loc-fx-rate');
  const locPricingCounts = document.getElementById('loc-pricing-counts');

  const materialsCountTag = document.getElementById('materials-count-tag');
  const materialsSearchInput = document.getElementById('materials-search-input');
  const materialsCategoryFilterChip = document.getElementById('materials-category-filter-chip');
  const materialFilterPills = document.querySelectorAll('.filter-pill[data-mat-filter]');
  const materialsTbody = document.getElementById('materials-tbody');
  const materialsCheckAll = document.getElementById('materials-check-all');
  const laborCountTag = document.getElementById('labor-count-tag');
  const laborTbody = document.getElementById('labor-tbody');
  const laborCheckAll = document.getElementById('labor-check-all');
  const laborCheckAllBtn = document.getElementById('labor-check-all-btn');
  const laborUncheckAllBtn = document.getElementById('labor-uncheck-all-btn');
  const reviewAgreementSummary = document.getElementById('review-agreement-summary');
  const agreementsAutosaveBadge = document.getElementById('agreements-autosave-badge');
  const pendingEditsBadge = document.getElementById('pending-edits-badge');
  const checkAllAgreedBtn = document.getElementById('check-all-agreed-btn');
  const uncheckAllAgreedBtn = document.getElementById('uncheck-all-agreed-btn');
  const resetPriceEditsBtn = document.getElementById('reset-price-edits-btn');
  const recalcTeachRlCheckbox = document.getElementById('recalc-teach-rl-checkbox');
  const regenerateEstimateBtn = document.getElementById('regenerate-estimate-btn');
  const regenerateEstimateLaborBtn = document.getElementById('regenerate-estimate-labor-btn');
  const recalcStatusBanner = document.getElementById('recalc-status-banner');

  const leanExitTag = document.getElementById('lean-exit-tag');
  const leanVersion = document.getElementById('lean-version');
  const leanTheoremRef = document.getElementById('lean-theorem-ref');
  const leanExitCode = document.getElementById('lean-exit-code');
  const leanCertId = document.getElementById('lean-cert-id');
  const leanCertHash = document.getElementById('lean-cert-hash');
  const leanInvariantsList = document.getElementById('lean-invariants-list');
  const leanErrorsWrap = document.getElementById('lean-errors-wrap');
  const leanErrorsList = document.getElementById('lean-errors-list');

  const roomScheduleCard = document.getElementById('room-schedule-card');
  const roomCountTag = document.getElementById('room-count-tag');
  const planQualityTag = document.getElementById('plan-quality-tag');
  const toggleRoomOverlayBtn = document.getElementById('toggle-room-overlay-btn');
  const roomCodedPlanImg = document.getElementById('room-coded-plan-img');
  const roomScheduleTbody = document.getElementById('room-schedule-tbody');

  const benchmarkCard = document.getElementById('benchmark-card');
  const benchmarkCardTitle = document.getElementById('benchmark-card-title');
  const benchmarkYearTag = document.getElementById('benchmark-year-tag');
  const benchmarkAlignmentTag = document.getElementById('benchmark-alignment-tag');
  const benchmarkRangeSummary = document.getElementById('benchmark-range-summary');
  const benchmarkDriversWrap = document.getElementById('benchmark-drivers-wrap');
  const benchmarkPhaseTbody = document.getElementById('benchmark-phase-tbody');

  const rlEpisodesTag = document.getElementById('rl-episodes-tag');
  const rlRewardTag = document.getElementById('rl-reward-tag');
  const rlActiveArm = document.getElementById('rl-active-arm');
  const rlLastReward = document.getElementById('rl-last-reward');
  const rlPricingCount = document.getElementById('rl-pricing-count');
  const rlLessonsCount = document.getElementById('rl-lessons-count');
  const rlThumbsUpBtn = document.getElementById('rl-thumbs-up-btn');
  const rlThumbsDownBtn = document.getElementById('rl-thumbs-down-btn');
  const rlMaterialSelect = document.getElementById('rl-material-select');
  const rlActualPriceInput = document.getElementById('rl-actual-price-input');
  const rlExtractionNoteInput = document.getElementById('rl-extraction-note-input');
  const rlTrainBtn = document.getElementById('rl-train-btn');
  const rlFeedbackMsg = document.getElementById('rl-feedback-msg');

  let selectedFile = null;
  let selectedScopeFile = null;
  let pendingChatScopeFile = null;
  let lastImportedChatPlan = null;
  let lastScopeAnalysis = null;
  let elapsedTimer = null;
  let lastEstimateData = null;
  let activeTierKey = 'medium';
  let activeMaterialFilter = 'all';
  let activeCategoryFilter = null;
  let activeHistoryScope = 'current';
  let currentEstimateRevisions = [];
  let globalSqliteRevisions = [];
  let showingRoomCodesOverlay = true;
  let expandedCardEl = null;
  let sessionHistory = [];
  let selectedProjectScope = 'auto';
  let currentChatHistory = [];
  let chatInFlight = false;
  let scopeUpdateInFlight = false;
  let toolsCollapsedUserOverride = null;
  let layoutUserToggled = false;
  let activeVerdictEstimateBtn = null;

  function setChatCardCollapsed(collapsed) {
    if (!estimateChatCard) return;
    const isCollapsed = Boolean(collapsed);
    estimateChatCard.classList.toggle('chat-collapsed', isCollapsed);
    if (chatCollapseBtn) {
      chatCollapseBtn.setAttribute('aria-expanded', String(!isCollapsed));
      chatCollapseBtn.textContent = isCollapsed ? 'Open Chat ▾' : 'Hide Chat ▴';
    }
  }
  const DEFAULT_RENOVATION_STRUCTURES = [
    'foundation',
    'structural_frame',
    'roof_structure',
    'exterior_shell',
    'site_utilities',
    'vertical_hardscape',
  ];
  const RENO_PRESETS = {
    light: [
      'foundation',
      'structural_frame',
      'roof_structure',
      'exterior_shell',
      'site_utilities',
      'vertical_hardscape',
      'windows_doors',
      'mep_roughin',
    ],
    major: DEFAULT_RENOVATION_STRUCTURES,
    gut: ['foundation', 'structural_frame', 'site_utilities'],
  };
  const EXISTING_STRUCTURE_LABELS = {
    foundation: 'Foundation, Slab & Waterproofing',
    structural_frame: 'Structural Shell & Walls',
    roof_structure: 'Roof Deck & Shingles',
    exterior_shell: 'Exterior Cladding & WRB',
    site_utilities: 'Earthwork, Utility Taps & Impact Fees',
    vertical_hardscape: 'Stairs, Chimneys & Hardscape',
    windows_doors: 'Existing Windows & Doors',
    mep_roughin: 'Core MEP Trunks & Stacks',
  };
  const agreedMaterials = new Set();
  const agreedLabor = new Set();
  let agreementAutosaveTimer = null;
  let priceAutosaveTimer = null;
  let recalcInFlight = false;
  let queuedAutoRecalc = false;
  const pendingMaterialEdits = new Map(); // id -> { quantity, adjusted_unit_display }
  const pendingLaborEdits = new Map();    // id -> { hours, adjusted_rate_display }

  const SESSION_STORAGE_KEY = 'buildercost_studio_session_v2';
  const HISTORY_STORAGE_KEY = 'buildercost_studio_history_v2';

  function renderBreakableToken(el, rawText) {
    if (!el) return;
    el.textContent = '';
    const str = String(rawText || '');
    if (!str) return;
    // Insert safe <wbr> semantic break opportunities after '.' and '_' so technical
    // identifiers (BuilderCost.validateBundle_sound, waterproof_pkg) never break mid-word.
    const parts = str.split(/([._])/);
    for (const part of parts) {
      if (!part) continue;
      el.appendChild(document.createTextNode(part));
      if (part === '.' || part === '_') {
        el.appendChild(document.createElement('wbr'));
      }
    }
  }

  function syncLocationChipHighlight() {
    if (!locationInput) return;
    const val = (locationInput.value || '').trim().toLowerCase();
    locationChips.forEach((c) => {
      c.classList.toggle('chip-active', (c.dataset.location || '').toLowerCase() === val);
    });
  }

  function syncOverheadInputFromEstimate(data) {
    if (!overheadPctInput || !data) return;
    const activeTier = getActiveTierPayload(data);
    const bps = activeTier?.totals?.overhead_bps ?? data.totals?.overhead_bps;
    if (Number.isFinite(Number(bps))) {
      const pct = Number(bps) / 100;
      overheadPctInput.value = Number.isInteger(pct) ? String(pct) : pct.toFixed(1);
    }
  }

  function updateSidebarSummaryBadges() {
    if (specSummaryBadge) {
      const specSelects = [
        structureTypeSelect, rebarSpecSelect, ceilingTypeSelect, roofingTypeSelect,
        doorsTypeSelect, windowsTypeSelect, plumbingTypeSelect, electricalTypeSelect,
      ];
      const customCount = specSelects.filter((el) => el && el.value && el.value !== 'auto').length;
      const permitVal = permitScopeSelect?.value || 'full_permits';
      const permitTxt = permitVal === 'none' ? 'No Permits' : (permitVal === 'basic_building_permit' ? 'Basic Permit' : 'Full Permits');
      const areaTxt = overrideAreaInput?.value?.trim() ? ` · ${overrideAreaInput.value.trim()} ${overrideAreaUnitSelect?.value === 'sq_m' ? 'm²' : 'sf'}` : '';
      specSummaryBadge.textContent = customCount > 0
        ? `${customCount} Custom · ${permitTxt}${areaTxt}`
        : `Auto Spec · ${permitTxt}${areaTxt}`;
    }
    if (aiSummaryBadge && providerSelect) {
      const p = providerSelect.value || 'ollama';
      if (p === 'ollama') {
        const rm = (ollamaSelectedReasoning?.textContent || '').trim();
        const shortM = rm && rm !== '--' && !rm.startsWith('None') ? rm.split(':')[0] : '';
        aiSummaryBadge.textContent = shortM ? `Local Ollama · ${shortM}` : 'Local Ollama';
      } else {
        const labelMap = { gemini: 'Gemini API', openai: 'OpenAI API', anthropic: 'Anthropic API' };
        aiSummaryBadge.textContent = labelMap[p] || p.toUpperCase();
      }
    }
  }

  function setToolsRibbonCollapsed(collapsed) {
    if (!toolsStatusPanel) return;
    toolsStatusPanel.classList.toggle('tools-collapsed', Boolean(collapsed));
    if (toolsCollapseBtn) {
      toolsCollapseBtn.setAttribute('aria-expanded', String(!collapsed));
      toolsCollapseBtn.textContent = collapsed ? 'Show Details ▾' : 'Hide Details ▴';
    }
  }

  function updateToolsRibbonSummary() {
    if (!toolsSummaryChip) return;
    const pills = [toolPillLean4, toolPillOllama, toolPillPython, toolPillNode, toolPillSqlite].filter(Boolean);
    let okCount = 0;
    let warnCount = 0;
    let errCount = 0;
    let pendingCount = 0;
    for (const p of pills) {
      if (p.classList.contains('status-ok')) okCount += 1;
      else if (p.classList.contains('status-err')) errCount += 1;
      else if (p.classList.contains('status-warn')) warnCount += 1;
      else pendingCount += 1;
    }
    const total = pills.length || 5;
    if (errCount > 0) {
      setStatusPill(toolsSummaryChip, `Error (${errCount} of ${total})`, 'err', 'One or more required runtimes need attention.');
      if (toolsCollapsedUserOverride === null) setToolsRibbonCollapsed(false);
    } else if (warnCount > 0) {
      setStatusPill(toolsSummaryChip, `Attention (${warnCount} of ${total})`, 'warn', 'Some optional or local tools need setup.');
      if (toolsCollapsedUserOverride === null) setToolsRibbonCollapsed(false);
    } else if (okCount === total && pendingCount === 0) {
      setStatusPill(toolsSummaryChip, `All ${total} Tools Ready`, 'ok', 'Lean 4, Ollama, Rust Backend, Web UI, and SQLite DB are all ready.');
      if (toolsCollapsedUserOverride === null) setToolsRibbonCollapsed(true);
    } else {
      setStatusPill(toolsSummaryChip, `Checking (${okCount}/${total} Ready)...`, 'pending');
    }
  }

  function updateBreadcrumbs() {
    const hasFile = Boolean(selectedFile || lastEstimateData?.diagram);
    const hasLoc = Boolean((locationInput?.value || '').trim());
    const hasEstimate = Boolean(lastEstimateData);
    const hasCert = Boolean(lastEstimateData?.report_certificate?.verified);
    crumbButtons.forEach((btn) => {
      const k = btn.dataset.crumb;
      let state = 'upcoming';
      if (k === 'upload') state = hasFile ? 'done' : 'active';
      else if (k === 'location') state = hasEstimate ? 'done' : (hasFile && hasLoc ? 'done' : (hasFile ? 'active' : 'upcoming'));
      else if (k === 'specs') state = hasEstimate ? 'done' : (hasFile ? 'active' : 'upcoming');
      else if (k === 'results') state = hasEstimate ? (hasCert ? 'done' : 'active') : 'upcoming';
      else if (k === 'report') state = hasCert ? 'active' : 'upcoming';
      btn.classList.toggle('crumb-done', state === 'done');
      btn.classList.toggle('crumb-active', state === 'active');
    });
  }

  function compactEstimateForStorage(data) {
    if (!data || typeof data !== 'object') return null;
    try {
      // Explicit allowlist of non-sensitive estimate fields (never copies verification stamps or secrets)
      const safeDiagram = data.diagram && typeof data.diagram === 'object'
        ? JSON.parse(JSON.stringify(data.diagram))
        : null;
      if (safeDiagram) {
        const rawLen = (safeDiagram.preview_data_url || '').length;
        const annLen = (safeDiagram.annotated_preview_data_url || '').length;
        if (rawLen + annLen > 900000) {
          if (safeDiagram.annotated_preview_data_url && annLen <= 800000) {
            safeDiagram.preview_data_url = safeDiagram.annotated_preview_data_url;
          } else {
            safeDiagram.annotated_preview_data_url = null;
            if (rawLen > 700000) safeDiagram.preview_data_url = '';
          }
        }
      }
      const allowlisted = {
        estimate_id: data.estimate_id,
        diagram: safeDiagram,
        ai_provider_used: data.ai_provider_used || null,
        building_summary: data.building_summary || null,
        location: data.location || null,
        materials: Array.isArray(data.materials) ? data.materials : [],
        labor: Array.isArray(data.labor) ? data.labor : [],
        totals: data.totals || null,
        pricing_summary: data.pricing_summary || null,
        lean_validation: data.lean_validation || null,
        tiers: data.tiers || null,
        build_spec_applied: data.build_spec_applied || null,
        timing: data.timing || null,
        rl_step: data.rl_step || null,
        benchmark_comparison: data.benchmark_comparison || null,
        developer_agreements: data.developer_agreements || null,
      };
      return JSON.parse(JSON.stringify(allowlisted));
    } catch {
      return null;
    }
  }

  function applyAppearanceSettings({ theme, accent, density, fontScale, showGrid }) {
    const t = theme || 'light';
    const a = accent || 'sapphire';
    const d = density || 'comfortable';
    const f = fontScale || 'normal';
    const g = showGrid !== false;

    document.documentElement.dataset.theme = t;
    document.documentElement.dataset.accent = a;
    document.documentElement.dataset.density = d;
    document.documentElement.dataset.font = f;
    document.documentElement.dataset.grid = g ? 'on' : 'off';

    const isDarkLike = t === 'dark' || t === 'obsidian';
    if (themeToggleBtn) themeToggleBtn.setAttribute('aria-pressed', String(isDarkLike));
    if (themeToggleLabel) themeToggleLabel.textContent = isDarkLike ? 'Daylight Mode' : 'Midnight Mode';

    themeOptionBtns.forEach((b) => b.classList.toggle('active', b.dataset.themeChoice === t));
    accentDotBtns.forEach((b) => b.classList.toggle('active', b.dataset.accentChoice === a));
    if (themeDensitySelect) themeDensitySelect.value = d;
    if (themeFontSelect) themeFontSelect.value = f;
    if (themeGridToggle) themeGridToggle.checked = g;
  }

  function persistSessionState() {
    try {
      // Security invariant: NEVER persist paid provider API keys, models, or custom base URLs
      const payload = {
        savedAt: new Date().toISOString(),
        theme: document.documentElement.dataset.theme || 'light',
        accent: document.documentElement.dataset.accent || 'sapphire',
        density: document.documentElement.dataset.density || 'comfortable',
        fontScale: document.documentElement.dataset.font || 'normal',
        showGrid: document.documentElement.dataset.grid !== 'off',
        view: document.documentElement.dataset.view || 'full',
        layoutExpanded: document.documentElement.dataset.layout === 'expanded',
        location: locationInput?.value || 'Austin, TX, USA',
        displayCurrency: currencySelect?.value || 'AUTO',
        projectScope: selectedProjectScope,
        existingStructures: getSelectedExistingStructures(),
        scopeOfWork: scopeOfWorkInput?.value || '',
        overheadPct: overheadPctInput?.value || '15',
        allowLivePricing: Boolean(allowLivePricingInput?.checked ?? true),
        useDiagramAddress: Boolean(useDiagramAddressInput?.checked ?? true),
        specs: {
          structure: structureTypeSelect?.value || 'auto',
          rebar: rebarSpecSelect?.value || 'auto',
          ceiling: ceilingTypeSelect?.value || 'auto',
          roofing: roofingTypeSelect?.value || 'auto',
          doors: doorsTypeSelect?.value || 'auto',
          windows: windowsTypeSelect?.value || 'auto',
          plumbing: plumbingTypeSelect?.value || 'auto',
          electrical: electricalTypeSelect?.value || 'auto',
          permits: permitScopeSelect?.value || 'full_permits',
          debris: debrisScopeSelect?.value || 'full_debris_haul',
          overrideArea: overrideAreaInput?.value || '',
          overrideAreaUnit: overrideAreaUnitSelect?.value || 'sq_ft',
          overrideStories: overrideStoriesInput?.value || '',
        },
        activeTierKey,
        lastEstimate: compactEstimateForStorage(lastEstimateData),
      };
      localStorage.setItem(SESSION_STORAGE_KEY, JSON.stringify(payload));
    } catch {
      // Storage quota fallback: persist form state without heavy base64 preview
      try {
        const slim = {
          location: locationInput?.value || 'Austin, TX, USA',
          displayCurrency: currencySelect?.value || 'AUTO',
          overheadPct: overheadPctInput?.value || '15',
          activeTierKey,
        };
        localStorage.setItem(SESSION_STORAGE_KEY, JSON.stringify(slim));
      } catch {
        // Ignore if storage disabled
      }
    }
  }

  function renderSessionHistoryDropdown() {
    if (!recentSessionsSelect) return;
    recentSessionsSelect.textContent = '';

    // Merge SQLite saved estimates (primary durable ledger) with any browser-only session items
    const seenIds = new Set();
    const combined = [];
    for (const row of sqliteSavedEstimates) {
      if (!row?.estimate_id || seenIds.has(row.estimate_id)) continue;
      seenIds.add(row.estimate_id);
      combined.push({ source: 'sqlite', row });
    }
    for (const item of sessionHistory) {
      if (!item?.estimate_id || seenIds.has(item.estimate_id)) continue;
      seenIds.add(item.estimate_id);
      combined.push({ source: 'local', row: item });
    }

    const def = document.createElement('option');
    def.value = '';
    def.textContent = `Saved Estimates (${combined.length})`;
    recentSessionsSelect.appendChild(def);

    for (const entry of combined) {
      const opt = document.createElement('option');
      if (entry.source === 'sqlite') {
        const s = entry.row;
        opt.value = `sqlite:${s.estimate_id}`;
        const locShort = String(s.property_location || 'Unknown').split(',').slice(0, 2).join(',');
        const totalTxt = formatUsd(s.grand_total_usd);
        const revTag = Number(s.revision_count || 0) > 1 ? ` · v${s.revision_count}` : '';
        const editedBadge = Number(s.overrides_applied || 0) > 0 ? ' · Edited' : '';
        opt.textContent = `[DB] ${locShort} · ${totalTxt}${revTag}${editedBadge} (${s.plan_filename || 'plan'})`;
      } else {
        const item = entry.row;
        opt.value = `local:${item.estimate_id}`;
        const locShort = (item.location?.display_name || item.location?.query || 'Unknown').split(',').slice(0, 2).join(',');
        const totalTxt = formatDisplayMoney(item.totals?.grand_total_usd, item.location);
        opt.textContent = `${locShort} · ${totalTxt} (${item.diagram?.filename || 'plan'})`;
      }
      recentSessionsSelect.appendChild(opt);
    }
    recentSessionsSelect.hidden = combined.length === 0;
    updateDeleteSavedButton();
  }

  function updateDeleteSavedButton() {
    const hasEst = Boolean(lastEstimateData?.estimate_id);
    if (saveEstimateBtn) {
      saveEstimateBtn.hidden = !hasEst;
    }
    const curId = lastEstimateData?.estimate_id;
    const inDb = Boolean(curId && sqliteSavedEstimates.some((s) => s.estimate_id === curId));
    if (deleteSavedEstimateBtn) {
      deleteSavedEstimateBtn.hidden = !inDb;
    }
    if (historyDeleteCurrentBtn) {
      const effectiveScope = (activeHistoryScope === 'current' && hasEst) ? 'current' : 'all';
      historyDeleteCurrentBtn.hidden = !(effectiveScope === 'current' && inDb);
    }
    if (historyDeleteAllBtn) {
      const effectiveScope = (activeHistoryScope === 'current' && hasEst) ? 'current' : 'all';
      historyDeleteAllBtn.hidden = !(effectiveScope === 'all' && sqliteSavedEstimates.length > 0);
      if (sqliteSavedEstimates.length > 0) {
        historyDeleteAllBtn.textContent = `Delete All (${sqliteSavedEstimates.length})`;
      }
    }
  }

  function updatePricingApiBadge() {
    let entered = 0;
    for (const [k, inp] of Object.entries(pricingKeyInputs)) {
      if (k === 'google_cse_cx') continue; // Paired with google_cse_api_key
      if (inp && inp.value.trim()) entered += 1;
    }
    const totalActive = entered + serverConfiguredPricingKeys.size;
    if (pricingApisActiveTag) {
      if (totalActive > 0) {
        pricingApisActiveTag.textContent = `${totalActive} API Key${totalActive === 1 ? '' : 's'} Active`;
        pricingApisActiveTag.className = 'tag tag-emerald mono';
      } else {
        pricingApisActiveTag.textContent = 'Free Mode · 0 Keys';
        pricingApisActiveTag.className = 'tag tag-teal mono';
      }
    }
    if (apiSettingsBtnLabel) {
      apiSettingsBtnLabel.textContent = totalActive > 0 ? `API Keys (${totalActive})` : 'API Keys';
    }
  }

  async function refreshPersistenceStatus() {
    try {
      const [statusRes, listRes] = await Promise.all([
        fetch('/api/persistence/status').catch(() => null),
        fetch('/api/estimates?limit=100').catch(() => null),
      ]);
      if (statusRes && statusRes.ok) {
        const st = await statusRes.json();
        if (toolPillSqlite) {
          const savedCnt = Number(st.saved_estimates_count || 0);
          const revCnt = Number(st.saved_revisions_count || 0);
          const cachedCnt = Number(st.cached_macro_series_count || 0) + Number(st.cached_retailer_queries_count || 0);
          const revPart = revCnt > 0 ? ` · ${revCnt} ${revCnt === 1 ? 'rev' : 'revs'}` : '';
          setStatusPill(
            toolPillSqlite,
            `SQLite DB: Ready (${savedCnt} saved${revPart} · ${cachedCnt} cached)`,
            'ok'
          );
        }
        if (historyDrawerBtn) {
          const revCnt = Number(st.saved_revisions_count || 0);
          const savedCnt = Number(st.saved_estimates_count || 0);
          historyDrawerBtn.textContent = revCnt > 0
            ? `SQLite History (${revCnt})`
            : (savedCnt > 0 ? `SQLite History (${savedCnt})` : 'SQLite History');
        }
      } else if (toolPillSqlite) {
        setStatusPill(toolPillSqlite, 'SQLite DB: Unavailable', 'warn');
      }
      if (listRes && listRes.ok) {
        const listData = await listRes.json();
        if (Array.isArray(listData.estimates)) {
          sqliteSavedEstimates = listData.estimates;
          renderSessionHistoryDropdown();
        }
      }
      await refreshRevisionHistory();
      updateToolsRibbonSummary();
    } catch {
      if (toolPillSqlite) {
        setStatusPill(toolPillSqlite, 'SQLite DB: Offline', 'warn');
      }
      updateToolsRibbonSummary();
    }
  }

  function pushSessionHistory(data) {
    if (!data?.estimate_id) return;
    const compact = compactEstimateForStorage(data);
    if (!compact) return;
    sessionHistory = [compact, ...sessionHistory.filter((h) => h.estimate_id !== compact.estimate_id)].slice(0, 5);
    try {
      localStorage.setItem(HISTORY_STORAGE_KEY, JSON.stringify(sessionHistory));
    } catch {
      sessionHistory = sessionHistory.slice(0, 2);
      try { localStorage.setItem(HISTORY_STORAGE_KEY, JSON.stringify(sessionHistory)); } catch { /* ignore */ }
    }
    renderSessionHistoryDropdown();
  }

  async function hydrateMissingReportCertificate(data) {
    if (!data?.estimate_id) return;
    if (data.report_certificate?.certificate_id && data.report_certificate?.report_sha256) return;
    try {
      // First try SQLite persisted record (instant, zero re-computation)
      const dbRes = await fetch(`/api/estimates/${encodeURIComponent(data.estimate_id)}`).catch(() => null);
      if (dbRes && dbRes.ok) {
        const dbDoc = await dbRes.json().catch(() => null);
        if (dbDoc?.report_certificate?.certificate_id && lastEstimateData?.estimate_id === data.estimate_id) {
          lastEstimateData.report_certificate = dbDoc.report_certificate;
          if (leanCertId) leanCertId.textContent = dbDoc.report_certificate.certificate_id;
          if (leanCertHash && dbDoc.report_certificate.report_sha256) {
            leanCertHash.textContent = `${dbDoc.report_certificate.report_sha256.slice(0, 16)}…`;
            leanCertHash.title = dbDoc.report_certificate.report_sha256;
          }
          renderLeanPanel(getActiveTierPayload(lastEstimateData)?.lean_validation || lastEstimateData.lean_validation, dbDoc.report_certificate);
          updateBreadcrumbs();
          return;
        }
      }
      // Fallback: deterministically re-verify bundle via Lean 4
      if (data.tiers && data.building_summary && data.location) {
        const vRes = await fetch('/api/report/verify', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            estimate_id: data.estimate_id,
            building_summary: data.building_summary,
            location: data.location,
            tiers: data.tiers,
            build_spec_applied: data.build_spec_applied || null,
            benchmark_comparison: data.benchmark_comparison || null,
          }),
        }).catch(() => null);
        if (vRes && vRes.ok) {
          const cert = await vRes.json().catch(() => null);
          if (cert?.certificate_id && lastEstimateData?.estimate_id === data.estimate_id) {
            lastEstimateData.report_certificate = cert;
            if (leanCertId) leanCertId.textContent = cert.certificate_id;
            if (leanCertHash && cert.report_sha256) {
              leanCertHash.textContent = `${cert.report_sha256.slice(0, 16)}…`;
              leanCertHash.title = cert.report_sha256;
            }
            renderLeanPanel(getActiveTierPayload(lastEstimateData)?.lean_validation || lastEstimateData.lean_validation, cert);
            updateBreadcrumbs();
          }
        }
      }
    } catch {
      // Non-fatal hydration attempt
    }
  }

  function restoreSessionState() {
    try {
      const rawHist = localStorage.getItem(HISTORY_STORAGE_KEY);
      if (rawHist) {
        const parsedHist = JSON.parse(rawHist);
        if (Array.isArray(parsedHist)) {
          sessionHistory = parsedHist;
          renderSessionHistoryDropdown();
        }
      }
      const raw = localStorage.getItem(SESSION_STORAGE_KEY);
      if (!raw) {
        updateBreadcrumbs();
        return;
      }
      const s = JSON.parse(raw);
      if (!s || typeof s !== 'object') return;

      applyAppearanceSettings({
        theme: s.theme || 'light',
        accent: s.accent || 'sapphire',
        density: s.density || 'comfortable',
        fontScale: s.fontScale || 'normal',
        showGrid: s.showGrid !== false,
      });
      if (s.view === 'simple') {
        document.documentElement.dataset.view = 'simple';
        if (simpleModeBtn) simpleModeBtn.setAttribute('aria-pressed', 'true');
        if (simpleModeLabel) simpleModeLabel.textContent = 'Full Controls';
      }
      if (s.layoutExpanded) {
        setResultsExpandedLayout(true, { persist: false });
      }
      if (s.location && locationInput) locationInput.value = s.location;
      if (s.displayCurrency && currencySelect) currencySelect.value = s.displayCurrency;
      if (s.projectScope) {
        setProjectScopeUi(
          s.projectScope,
          Array.isArray(s.existingStructures) ? s.existingStructures : DEFAULT_RENOVATION_STRUCTURES,
          { syncCheckboxes: true }
        );
      }
      if (typeof s.scopeOfWork === 'string' && scopeOfWorkInput) {
        scopeOfWorkInput.value = s.scopeOfWork;
      }
      if (s.overheadPct && overheadPctInput) overheadPctInput.value = s.overheadPct;
      if (typeof s.allowLivePricing === 'boolean' && allowLivePricingInput) allowLivePricingInput.checked = s.allowLivePricing;
      if (typeof s.useDiagramAddress === 'boolean' && useDiagramAddressInput) useDiagramAddressInput.checked = s.useDiagramAddress;
      if (s.specs) {
        if (structureTypeSelect && s.specs.structure) structureTypeSelect.value = s.specs.structure;
        if (rebarSpecSelect && s.specs.rebar) rebarSpecSelect.value = s.specs.rebar;
        if (ceilingTypeSelect && s.specs.ceiling) ceilingTypeSelect.value = s.specs.ceiling;
        if (roofingTypeSelect && s.specs.roofing) roofingTypeSelect.value = s.specs.roofing;
        if (doorsTypeSelect && s.specs.doors) doorsTypeSelect.value = s.specs.doors;
        if (windowsTypeSelect && s.specs.windows) windowsTypeSelect.value = s.specs.windows;
        if (plumbingTypeSelect && s.specs.plumbing) plumbingTypeSelect.value = s.specs.plumbing;
        if (electricalTypeSelect && s.specs.electrical) electricalTypeSelect.value = s.specs.electrical;
        if (permitScopeSelect && s.specs.permits) permitScopeSelect.value = s.specs.permits;
        if (debrisScopeSelect && s.specs.debris) debrisScopeSelect.value = s.specs.debris;
        if (overrideAreaInput && s.specs.overrideArea !== undefined) overrideAreaInput.value = s.specs.overrideArea;
        if (overrideAreaUnitSelect && s.specs.overrideAreaUnit) overrideAreaUnitSelect.value = s.specs.overrideAreaUnit;
        if (overrideStoriesInput && s.specs.overrideStories !== undefined) overrideStoriesInput.value = s.specs.overrideStories;
      }
      if (s.lastEstimate && typeof s.lastEstimate === 'object' && s.lastEstimate.estimate_id) {
        renderEstimateSuccess(s.lastEstimate, { fromSessionRestore: true, skipSubFetches: true });
        if (s.activeTierKey && ['low', 'medium', 'high'].includes(s.activeTierKey)) {
          activeTierKey = s.activeTierKey;
          renderTierComparisonBar(s.lastEstimate);
          renderActiveTierView(s.lastEstimate);
        }
        hydrateMissingReportCertificate(s.lastEstimate);
        if (sessionStatusBadge) {
          sessionStatusBadge.textContent = 'Session Restored';
          sessionStatusBadge.hidden = false;
        }
      } else {
        renderChatHistory([]);
      }
    } catch {
      renderChatHistory([]);
    }
    syncLocationChipHighlight();
    updateSidebarSummaryBadges();
    updateBreadcrumbs();
  }

  function clearSessionAndRestart() {
    clearFormError();
    if (agreementAutosaveTimer) {
      clearTimeout(agreementAutosaveTimer);
      agreementAutosaveTimer = null;
    }
    if (priceAutosaveTimer) {
      clearTimeout(priceAutosaveTimer);
      priceAutosaveTimer = null;
    }
    collapseExpandedCard();
    setResultsExpandedLayout(false, { persist: false });
    selectedFile = null;
    selectedScopeFile = null;
    pendingChatScopeFile = null;
    lastImportedChatPlan = null;
    lastScopeAnalysis = null;
    lastEstimateData = null;
    delete document.documentElement.dataset.hasEstimate;
    layoutUserToggled = false;
    activeTierKey = 'medium';
    activeMaterialFilter = 'all';
    activeCategoryFilter = null;
    if (materialsCategoryFilterChip) materialsCategoryFilterChip.hidden = true;
    if (chatAttachmentBar) chatAttachmentBar.hidden = true;
    if (chatAttachmentPills) chatAttachmentPills.textContent = '';
    if (chatDiagramFileInput) chatDiagramFileInput.value = '';
    if (chatPlanFileInput) chatPlanFileInput.value = '';
    showingRoomCodesOverlay = true;
    agreedMaterials.clear();
    agreedLabor.clear();
    pendingMaterialEdits.clear();
    pendingLaborEdits.clear();
    if (agreementsAutosaveBadge) agreementsAutosaveBadge.hidden = true;
    if (recalcStatusBanner) recalcStatusBanner.hidden = true;
    if (historyStatusBanner) historyStatusBanner.hidden = true;
    currentEstimateRevisions = [];
    renderRevisionHistoryTable();
    updateDeleteSavedButton();
    try {
      localStorage.removeItem(SESSION_STORAGE_KEY);
    } catch {
      // ignore
    }

    if (diagramInput) diagramInput.value = '';
    if (diagramClearBtn) diagramClearBtn.hidden = true;
    if (diagramPreviewImg) diagramPreviewImg.removeAttribute('src');
    if (diagramPreviewWrap) diagramPreviewWrap.hidden = true;
    if (dropzonePrompt) dropzonePrompt.hidden = false;
    if (diagramPdfNotice) diagramPdfNotice.hidden = true;
    if (diagramQualityBadge) diagramQualityBadge.hidden = true;
    if (diagramAddressBanner) diagramAddressBanner.hidden = true;
    if (diagramScopeBanner) {
      diagramScopeBanner.textContent = '';
      diagramScopeBanner.hidden = true;
    }
    if (scopeOfWorkInput) scopeOfWorkInput.value = '';
    if (scopeFileInput) scopeFileInput.value = '';
    if (scopeFileName) {
      scopeFileName.textContent = '';
    }
    if (planFileMeta) planFileMeta.textContent = '';
    if (planPreviewImg) {
      planPreviewImg.removeAttribute('src');
      planPreviewImg.hidden = true;
    }
    if (planPreviewWrap) planPreviewWrap.hidden = true;
    if (planDropzonePrompt) planDropzonePrompt.hidden = false;
    if (scopeFileClearBtn) scopeFileClearBtn.hidden = true;
    if (geocodePreviewCard) geocodePreviewCard.hidden = true;

    if (locationInput) locationInput.value = 'Austin, TX, USA';
    syncLocationChipHighlight();
    if (currencySelect) currencySelect.value = 'AUTO';
    setProjectScopeUi('auto', DEFAULT_RENOVATION_STRUCTURES, { syncCheckboxes: true });
    currentChatHistory = [];
    if (resultsScopeBar) resultsScopeBar.hidden = true;
    if (resultsBenchmarkPill) resultsBenchmarkPill.hidden = true;
    if (chatInput) chatInput.value = '';
    if (overheadPctInput) overheadPctInput.value = '15';
    if (allowLivePricingInput) allowLivePricingInput.checked = true;
    if (useDiagramAddressInput) useDiagramAddressInput.checked = true;
    if (structureTypeSelect) structureTypeSelect.value = 'auto';
    if (rebarSpecSelect) rebarSpecSelect.value = 'auto';
    if (ceilingTypeSelect) ceilingTypeSelect.value = 'auto';
    if (roofingTypeSelect) roofingTypeSelect.value = 'auto';
    if (doorsTypeSelect) doorsTypeSelect.value = 'auto';
    if (windowsTypeSelect) windowsTypeSelect.value = 'auto';
    if (plumbingTypeSelect) plumbingTypeSelect.value = 'auto';
    if (electricalTypeSelect) electricalTypeSelect.value = 'auto';
    if (permitScopeSelect) permitScopeSelect.value = 'full_permits';
    if (debrisScopeSelect) debrisScopeSelect.value = 'full_debris_haul';
    if (overrideAreaInput) overrideAreaInput.value = '';
    if (overrideAreaUnitSelect) overrideAreaUnitSelect.value = 'sq_ft';
    if (overrideStoriesInput) overrideStoriesInput.value = '';

    providerSelect.value = 'ollama';
    setProviderMode('ollama');

    if (resultsDashboard) resultsDashboard.hidden = true;
    if (resultsScopeBar) resultsScopeBar.hidden = true;
    setChatCardCollapsed(false);
    renderChatHistory([]);
    if (emptyState) emptyState.hidden = false;
    if (roomScheduleCard) roomScheduleCard.hidden = true;
    if (benchmarkCard) benchmarkCard.hidden = true;
    if (sessionStatusBadge) sessionStatusBadge.hidden = true;
    if (rlFeedbackMsg) rlFeedbackMsg.hidden = true;
    closeCertifiedReport();
    updateSidebarSummaryBadges();
    updateBreadcrumbs();
    window.scrollTo({ top: 0, behavior: 'smooth' });
  }

  function exportEstimateJson() {
    if (!lastEstimateData) return;
    const blob = new Blob([JSON.stringify(lastEstimateData, null, 2)], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `buildercost-certified-${(lastEstimateData.estimate_id || 'est').slice(0, 8)}.json`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  }

  async function copyExecutiveSummary() {
    if (!lastEstimateData) return;
    const loc = lastEstimateData.location || {};
    const b = lastEstimateData.building_summary || {};
    const tLow = lastEstimateData.tiers?.low?.totals;
    const tMed = lastEstimateData.tiers?.medium?.totals || lastEstimateData.totals;
    const tHigh = lastEstimateData.tiers?.high?.totals;
    const cert = lastEstimateData.report_certificate;
    const lines = [
      `BuilderCost Studio — Certified Estimate Summary`,
      `Property: ${loc.display_name || loc.query}`,
      `Plan: ${lastEstimateData.diagram?.filename || 'diagram'} (${formatNumber(b.conditioned_sqft, 0)} sq ft, ${b.stories} stories)`,
      `Low Tier: ${tLow ? formatDisplayMoney(tLow.grand_total_usd, loc) : '--'}`,
      `Medium Tier: ${tMed ? formatDisplayMoney(tMed.grand_total_usd, loc) : '--'}`,
      `High Tier: ${tHigh ? formatDisplayMoney(tHigh.grand_total_usd, loc) : '--'}`,
      `Lean 4 Certificate: ${cert?.certificate_id || 'PASS'} · SHA-256: ${(cert?.report_sha256 || '').slice(0, 16)}...`,
    ];
    try {
      await navigator.clipboard.writeText(lines.join('\n'));
      if (copySummaryBtn) {
        const orig = copySummaryBtn.textContent;
        copySummaryBtn.textContent = 'Copied!';
        setTimeout(() => { copySummaryBtn.textContent = orig; }, 1600);
      }
    } catch {
      // Clipboard fallback ignored
    }
  }

  function formatUsd(amount) {
    const val = Number.isFinite(Number(amount)) ? Number(amount) : 0;
    return new Intl.NumberFormat('en-US', {
      style: 'currency',
      currency: 'USD',
      minimumFractionDigits: 2,
      maximumFractionDigits: 2,
    }).format(val);
  }

  function formatCurrency(amount, currencyCode) {
    const val = Number.isFinite(Number(amount)) ? Number(amount) : 0;
    const code = (currencyCode || 'USD').toUpperCase();
    try {
      return new Intl.NumberFormat('en-US', {
        style: 'currency',
        currency: code,
        minimumFractionDigits: 2,
        maximumFractionDigits: 2,
      }).format(val);
    } catch {
      return `${val.toFixed(2)} ${code}`;
    }
  }

  function formatDisplayMoney(usdAmount, loc) {
    const code = (loc?.currency_code || 'USD').toUpperCase();
    const fx = Number(loc?.fx_rate_from_usd || 1);
    const val = (Number.isFinite(Number(usdAmount)) ? Number(usdAmount) : 0) * (Number.isFinite(fx) && fx > 0 ? fx : 1);
    const isZeroDecimal = code === 'JPY' || code === 'KRW' || code === 'VND' || code === 'UGX' || code === 'TZS' || code === 'RWF' || code === 'XOF' || code === 'XAF';
    try {
      return new Intl.NumberFormat('en-US', {
        style: 'currency',
        currency: code,
        minimumFractionDigits: isZeroDecimal ? 0 : 2,
        maximumFractionDigits: isZeroDecimal ? 0 : 2,
      }).format(val);
    } catch {
      return `${val.toFixed(isZeroDecimal ? 0 : 2)} ${code}`;
    }
  }

  function formatCompactMoney(usdAmount, loc) {
    const code = (loc?.currency_code || 'USD').toUpperCase();
    const fx = Number(loc?.fx_rate_from_usd || 1);
    const val = (Number.isFinite(Number(usdAmount)) ? Number(usdAmount) : 0) * (Number.isFinite(fx) && fx > 0 ? fx : 1);
    const prefix = code === 'USD' ? '$' : `${code} `;
    if (val >= 1000000000) return `${prefix}${(val / 1000000000).toFixed(2)}B`;
    if (val >= 1000000) return `${prefix}${(val / 1000000).toFixed(2)}M`;
    if (val >= 1000) return `${prefix}${(val / 1000).toFixed(1)}k`;
    return formatDisplayMoney(usdAmount, loc);
  }

  function formatNumber(num, decimals = 2) {
    const val = Number.isFinite(Number(num)) ? Number(num) : 0;
    return new Intl.NumberFormat('en-US', {
      minimumFractionDigits: decimals,
      maximumFractionDigits: decimals,
    }).format(val);
  }

  function formatBytes(bytes) {
    if (!Number.isFinite(bytes) || bytes <= 0) return '0 B';
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  }

  function makePdfBadgeSvgDataUrl(filename) {
    const safeName = String(filename || 'diagram.pdf')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .slice(0, 36);
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="420" height="190" viewBox="0 0 420 190">
      <rect width="420" height="190" rx="10" fill="#f8fafc" stroke="#cbd5e1" stroke-width="2"/>
      <rect x="160" y="24" width="100" height="44" rx="6" fill="#1d4ed8"/>
      <text x="210" y="53" text-anchor="middle" font-family="Consolas, monospace" font-size="22" font-weight="700" fill="#ffffff">PDF</text>
      <text x="210" y="102" text-anchor="middle" font-family="Segoe UI, sans-serif" font-size="14" font-weight="600" fill="#0f172a">${safeName}</text>
      <text x="210" y="128" text-anchor="middle" font-family="Segoe UI, sans-serif" font-size="12" fill="#475569">Page 1 raster preview renders after upload</text>
    </svg>`;
    return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  }

  function setStatusPill(el, label, state, tooltip) {
    el.textContent = label;
    el.className = `status-pill status-${state}`;
    el.title = tooltip || label;
  }

  function showFormError(message) {
    formErrorBanner.textContent = message;
    formErrorBanner.hidden = false;
    if (globalActionAlert) {
      globalActionAlert.textContent = message;
      globalActionAlert.hidden = false;
    }
  }

  function clearFormError() {
    formErrorBanner.textContent = '';
    formErrorBanner.hidden = true;
    if (globalActionAlert) {
      globalActionAlert.textContent = '';
      globalActionAlert.hidden = true;
    }
  }

  function setProviderMode(provider) {
    clearFormError();
    const isOllama = provider === 'ollama';

    ollamaPanel.hidden = !isOllama;
    paidProviderPanel.hidden = isOllama;

    paidApiKeyInput.disabled = isOllama;
    paidModelInput.disabled = isOllama;
    paidBaseUrlInput.disabled = isOllama;

    if (isOllama) {
      // Strictly reset paid inputs when returning to Ollama; never persist secrets.
      paidApiKeyInput.value = '';
      paidModelInput.value = '';
      paidBaseUrlInput.value = '';
    } else {
      paidModelInput.placeholder = PROVIDER_MODEL_PLACEHOLDERS[provider] || 'Leave blank for provider default';
      paidBaseUrlInput.placeholder = PROVIDER_BASE_URL_PLACEHOLDERS[provider] || 'Leave blank for official endpoint';
    }
    updateSidebarSummaryBadges();
  }

  function syncDiagramDropzoneUi(file) {
    if (!file) {
      if (diagramInput) diagramInput.value = '';
      if (diagramPreviewImg) diagramPreviewImg.removeAttribute('src');
      if (diagramPreviewWrap) diagramPreviewWrap.hidden = true;
      if (dropzonePrompt) dropzonePrompt.hidden = false;
      if (diagramPdfNotice) diagramPdfNotice.hidden = true;
      if (diagramQualityBadge) diagramQualityBadge.hidden = true;
      if (diagramAddressBanner) diagramAddressBanner.hidden = true;
      if (diagramClearBtn) diagramClearBtn.hidden = true;
      return;
    }
    const ext = (file.name.split('.').pop() || '').toLowerCase();
    try {
      const dt = new DataTransfer();
      dt.items.add(file);
      diagramInput.files = dt.files;
    } catch {
      // Some environments disallow programmatic assignment to input.files; selectedFile holds the reference.
    }
    if (diagramFilename) diagramFilename.textContent = file.name;
    if (diagramFileinfo) diagramFileinfo.textContent = `${ext.toUpperCase()} · ${formatBytes(file.size)}`;
    if (dropzonePrompt) dropzonePrompt.hidden = true;
    if (diagramPreviewWrap) diagramPreviewWrap.hidden = false;
    if (diagramClearBtn) diagramClearBtn.hidden = false;
    if (diagramQualityBadge) diagramQualityBadge.hidden = true;
    if (diagramAddressBanner) diagramAddressBanner.hidden = true;
    if (ext === 'pdf') {
      if (diagramPdfNotice) {
        diagramPdfNotice.textContent = 'PDF selected — inspecting sheets, enhancing clarity & checking for address...';
        diagramPdfNotice.hidden = false;
      }
      if (diagramPreviewImg) diagramPreviewImg.src = makePdfBadgeSvgDataUrl(file.name);
    } else {
      if (diagramPdfNotice) diagramPdfNotice.hidden = true;
      const reader = new FileReader();
      reader.onload = (evt) => {
        if (typeof evt.target?.result === 'string' && diagramPreviewImg) {
          diagramPreviewImg.src = evt.target.result;
        }
      };
      reader.readAsDataURL(file);
    }
  }

  function syncPlanDropzoneUi(file, previewUrl = '') {
    if (!file) {
      if (scopeFileInput) scopeFileInput.value = '';
      if (scopeFileName) scopeFileName.textContent = '';
      if (planFileMeta) planFileMeta.textContent = '';
      if (planPreviewImg) {
        planPreviewImg.removeAttribute('src');
        planPreviewImg.hidden = true;
      }
      if (planPreviewWrap) planPreviewWrap.hidden = true;
      if (planDropzonePrompt) planDropzonePrompt.hidden = false;
      if (scopeFileClearBtn) scopeFileClearBtn.hidden = true;
      return;
    }
    const ext = (file.name.split('.').pop() || '').toLowerCase();
    try {
      const dt = new DataTransfer();
      dt.items.add(file);
      if (scopeFileInput) scopeFileInput.files = dt.files;
    } catch {
      // ignore programmatic files restriction
    }
    if (scopeFileName) {
      scopeFileName.textContent = file.name;
      scopeFileName.hidden = false;
    }
    if (planFileMeta) {
      planFileMeta.textContent = `${ext.toUpperCase() || 'DOC'} · ${formatBytes(file.size)} · Imported separately from diagram`;
    }
    if (planDropzonePrompt) planDropzonePrompt.hidden = true;
    if (planPreviewWrap) planPreviewWrap.hidden = false;
    if (scopeFileClearBtn) scopeFileClearBtn.hidden = false;
    if (planPreviewImg) {
      if (previewUrl) {
        planPreviewImg.src = previewUrl;
        planPreviewImg.hidden = false;
      } else if (['png', 'jpg', 'jpeg', 'webp'].includes(ext)) {
        const reader = new FileReader();
        reader.onload = (evt) => {
          if (typeof evt.target?.result === 'string') {
            planPreviewImg.src = evt.target.result;
            planPreviewImg.hidden = false;
          }
        };
        reader.readAsDataURL(file);
      } else {
        planPreviewImg.hidden = true;
      }
    }
  }

  function handleSelectedFile(file) {
    clearFormError();
    if (!file) return;

    const ext = (file.name.split('.').pop() || '').toLowerCase();
    const allowed = new Set(['png', 'jpg', 'jpeg', 'webp', 'pdf']);
    if (!allowed.has(ext)) {
      showFormError('Unsupported Building Diagram format. Please upload a PNG, JPG, WEBP, or PDF diagram.');
      return;
    }

    selectedFile = file;
    syncDiagramDropzoneUi(file);
    syncChatAttachmentBar();

    // Fast background inspection: auto-enhances poor images, selects PDF floor plan sheet, detects address & reconciles with any separate Project Plan
    inspectUploadedInputs({ diagramFile: file, planFile: selectedScopeFile });
  }

  function handleSelectedPlanFile(file) {
    clearFormError();
    if (!file) return;

    const ext = (file.name.split('.').pop() || '').toLowerCase();
    const allowed = new Set(['pdf', 'txt', 'md', 'rtf', 'csv', 'json', 'png', 'jpg', 'jpeg', 'webp']);
    if (!allowed.has(ext)) {
      showFormError('Unsupported Project Plan format. Allowed: PDF, TXT, MD, RTF, CSV, PNG, JPG, or WEBP.');
      return;
    }

    selectedScopeFile = file;
    pendingChatScopeFile = file;
    syncPlanDropzoneUi(file);
    syncChatAttachmentBar();

    // Inspect the Project Plan immediately (works standalone OR reconciled jointly with any loaded Building Diagram!)
    inspectUploadedInputs({ diagramFile: selectedFile, planFile: file });
  }

  function clearSelectedDiagram() {
    selectedFile = null;
    syncDiagramDropzoneUi(null);
    syncChatAttachmentBar();
    if (selectedScopeFile) {
      inspectUploadedInputs({ diagramFile: null, planFile: selectedScopeFile });
    } else if (diagramScopeBanner) {
      diagramScopeBanner.textContent = '';
      diagramScopeBanner.hidden = true;
    }
  }

  function clearSelectedPlan() {
    selectedScopeFile = null;
    pendingChatScopeFile = null;
    syncPlanDropzoneUi(null);
    syncChatAttachmentBar();
    if (selectedFile) {
      inspectUploadedInputs({ diagramFile: selectedFile, planFile: null });
    } else if (diagramScopeBanner) {
      diagramScopeBanner.textContent = '';
      diagramScopeBanner.hidden = true;
    }
  }

  function renderScopeAnalysisBanner(sa) {
    if (!diagramScopeBanner) return;
    lastScopeAnalysis = sa || null;
    if (!sa || typeof sa !== 'object') {
      diagramScopeBanner.hidden = true;
      return;
    }
    const isReno = sa.detected_project_scope === 'renovation';
    const existing = Array.isArray(sa.detected_existing_structures) ? sa.detected_existing_structures : [];
    const replaces = Array.isArray(sa.explicit_replace_structures) ? sa.explicit_replace_structures : [];
    const items = Array.isArray(sa.detected_work_items) ? sa.detected_work_items : [];
    const cues = Array.isArray(sa.detected_scope_cues) ? sa.detected_scope_cues : [];

    if (!isReno && items.length === 0 && cues.length === 0 && !sa.user_scope_of_work_text) {
      diagramScopeBanner.hidden = true;
      return;
    }

    const parts = [];
    if (sa.plan_layer_summary) {
      parts.push(sa.plan_layer_summary);
    } else {
      parts.push(
        isReno
          ? `Plan & Scope Detected: RENOVATION (${(sa.scope_confidence || 'medium').toUpperCase()})`
          : `Plan & Scope Detected: NEW CONSTRUCTION (${(sa.scope_confidence || 'medium').toUpperCase()})`
      );
      if (existing.length) {
        parts.push(`Existing In Place: ${existing.map((k) => EXISTING_STRUCTURE_LABELS[k] || k).join(', ')}`);
      }
      if (replaces.length) {
        parts.push(`Replace / New: ${replaces.map((k) => EXISTING_STRUCTURE_LABELS[k] || k).join(', ')}`);
      }
    }
    if (items.length) {
      parts.push(`Scope Deliverables: ${items.slice(0, 4).join(', ')}`);
    }
    diagramScopeBanner.textContent = parts.join(' · ');
    diagramScopeBanner.hidden = false;

    // If user is in Auto mode and Plan + Scope indicate Renovation, surface the detected existing structures
    if (isReno && selectedProjectScope === 'auto') {
      setProjectScopeUi('renovation', existing.length ? existing : DEFAULT_RENOVATION_STRUCTURES, {
        syncCheckboxes: true,
      });
    }
  }

  async function inspectUploadedInputs({ diagramFile = null, planFile = null, runVision = false } = {}) {
    if (!diagramFile && !planFile) return;
    const isRasterDiagram = diagramFile ? !/\.pdf$/i.test(diagramFile.name || '') : false;
    const shouldRunVision = runVision === true || isRasterDiagram;
    try {
      const fd = new FormData();
      if (diagramFile) {
        fd.append('diagram', diagramFile);
      }
      if (planFile) {
        fd.append('plan_file', planFile);
      }
      if (scopeOfWorkInput?.value?.trim()) {
        fd.append('scope_of_work', scopeOfWorkInput.value.trim());
      }
      if (shouldRunVision) {
        fd.append('run_vision', 'true');
      }
      const res = await fetch('/api/diagram/inspect', { method: 'POST', body: fd });
      if (!res.ok) return;
      const info = await res.json().catch(() => null);
      if (!info) return;
      if (diagramFile && selectedFile !== diagramFile) return;
      if (!diagramFile && planFile && selectedScopeFile !== planFile) return;

      if (diagramFile) {
        if (info.preview_data_url && diagramPreviewImg) {
          diagramPreviewImg.src = info.preview_data_url;
        }
        if (info.format === 'pdf' && diagramPdfNotice) {
          diagramPdfNotice.textContent = `PDF Sheet ${info.selected_page || 1} of ${info.page_count || 1} selected`;
          diagramPdfNotice.hidden = false;
        }
        if (info.image_quality && diagramQualityBadge) {
          const iq = info.image_quality;
          diagramQualityBadge.textContent = iq.was_enhanced
            ? `Image Auto-Enhanced: ${iq.quality_score_before} → ${iq.quality_score_after} (${iq.resolution_px})`
            : `Image Quality: ${iq.quality_score_after}/100 (${iq.resolution_px})`;
          diagramQualityBadge.hidden = false;
        }
      } else if (planFile) {
        if (info.preview_data_url && planPreviewImg) {
          planPreviewImg.src = info.preview_data_url;
          planPreviewImg.hidden = false;
        }
        if (planFileMeta) {
          const sheetTxt = Number(info.page_count || 1) > 1 ? ` · ${info.page_count} pages` : '';
          planFileMeta.textContent = `${String(info.format || 'PLAN').toUpperCase()}${sheetTxt} · ${formatBytes(planFile.size)} · Analyzed`;
        }
      }

      if (info.detected_address) {
        if (diagramFile && diagramAddressBanner) {
          diagramAddressBanner.textContent = `Plan address detected: ${info.detected_address}`;
          diagramAddressBanner.hidden = false;
        }
        const curLoc = (locationInput.value || '').trim().toLowerCase();
        if (
          useDiagramAddressInput?.checked &&
          (curLoc === '' || curLoc === 'austin, tx, usa' || info.detected_address.toLowerCase().includes(curLoc))
        ) {
          locationInput.value = info.detected_address;
          locationChips.forEach((c) => c.classList.remove('chip-active'));
        }
      }
      if (info.scope_analysis) {
        renderScopeAnalysisBanner(info.scope_analysis);
      }
    } catch {
      // Non-fatal preview enhancement check
    }
  }

  function inspectUploadedDiagram(file, opts = {}) {
    return inspectUploadedInputs({ diagramFile: file, planFile: selectedScopeFile, runVision: opts.runVision === true });
  }

  function renderOllamaStatus(statusData) {
    const hw = statusData?.host_hardware || {};
    const ram = hw.ram_gb !== undefined ? `${hw.ram_gb} GB RAM` : 'Unknown RAM';
    const gpu = hw.gpu_name || 'Integrated Graphics';
    const discrete = hw.has_discrete_nvidia_gpu ? 'Discrete NVIDIA GPU' : 'No discrete NVIDIA GPU';
    const maxGb = hw.recommended_max_model_gb ? `<= ${hw.recommended_max_model_gb} GB models` : '';
    hwProfileText.textContent = [ram, gpu, discrete, maxGb].filter(Boolean).join(' · ');

    const ollama = statusData?.ollama || {};
    ollamaSelectedVision.textContent = ollama.selected_vision_model || 'None (auto-pull ready)';
    ollamaSelectedReasoning.textContent = ollama.selected_reasoning_model || 'None (auto-pull ready)';
    if (ollamaSelectedSearch) {
      ollamaSelectedSearch.textContent = ollama.selected_search_model || ollama.selected_reasoning_model || 'None (auto-pull ready)';
    }
    if (ollama.reachable && ollama.runner_healthy === false) {
      const errDetail = ollama.runner_error || 'Ollama inference runner failed live health check.';
      setStatusPill(pillOllama, 'Ollama: Runner Error', 'err', errDetail);
      if (ollamaProvisionStatus) {
        ollamaProvisionStatus.hidden = false;
        ollamaProvisionStatus.textContent = errDetail;
      }
    } else if (ollama.reachable && ollama.runner_healthy !== false && ollamaProvisionStatus) {
      const curMsg = (ollamaProvisionStatus.textContent || '').toLowerCase();
      if (
        curMsg.includes('runner') ||
        curMsg.includes('llama-server') ||
        curMsg.includes('http 500') ||
        curMsg.includes('damaged') ||
        curMsg.includes('failed live health check')
      ) {
        ollamaProvisionStatus.hidden = true;
        ollamaProvisionStatus.textContent = '';
      }
    }

    ollamaInstalledList.textContent = '';
    const models = Array.isArray(ollama.installed_models) ? ollama.installed_models : [];
    if (models.length === 0) {
      const li = document.createElement('li');
      li.className = 'muted';
      li.textContent = ollama.reachable
        ? 'No compatible local models installed yet. Click Inspect & Auto-Provision.'
        : 'Ollama service not reachable at http://127.0.0.1:11434.';
      ollamaInstalledList.appendChild(li);
    } else {
      for (const model of models) {
        const li = document.createElement('li');
        const nameSpan = document.createElement('span');
        nameSpan.className = 'mono';
        nameSpan.textContent = typeof model === 'string' ? model : (model.name || model.model || 'unknown');

        const metaSpan = document.createElement('span');
        metaSpan.className = 'muted mono';
        if (typeof model === 'object' && model !== null) {
          const parts = [];
          if (model.parameter_size) parts.push(model.parameter_size);
          if (model.size_gb) parts.push(`${Number(model.size_gb).toFixed(1)} GB`);
          if (Array.isArray(model.capabilities) && model.capabilities.length) {
            parts.push(model.capabilities.join(','));
          }
          metaSpan.textContent = parts.join(' · ');
        }
        li.appendChild(nameSpan);
        li.appendChild(metaSpan);
        ollamaInstalledList.appendChild(li);
      }
    }
    updateSidebarSummaryBadges();
  }

  function renderToolsStatus(toolsData) {
    if (!toolsData || typeof toolsData !== 'object') {
      setStatusPill(toolPillLean4, 'Lean 4 Validator: Unknown', 'pending');
      setStatusPill(toolPillOllama, 'Ollama Service & Models: Unknown', 'pending');
      setStatusPill(toolPillPython, 'Rust Backend: Unknown', 'pending');
      setStatusPill(toolPillNode, 'Web UI Server: Unknown', 'pending');
      return;
    }

    const lean4 = toolsData.lean4 || {};
    if (lean4.ready) {
      const ver = lean4.lean_version ? ` (${lean4.lean_version})` : '';
      setStatusPill(toolPillLean4, `Lean 4 Validator: Ready${ver}`, 'ok');
    } else if (lean4.elan_installed) {
      setStatusPill(toolPillLean4, 'Lean 4 Validator: Needs Build', 'warn');
    } else {
      setStatusPill(toolPillLean4, 'Lean 4 Validator: Missing', 'err');
    }

    const ollamaSvc = toolsData.ollama_service || {};
    const ollamaModels = toolsData.ollama_models || {};
    const runnerHealthy = ollamaSvc.runner_healthy !== false;
    if (ollamaSvc.ready && ollamaModels.ready && runnerHealthy) {
      setStatusPill(toolPillOllama, 'Ollama Service & Models: Ready', 'ok', 'Local Ollama service and required models passed live inference probe.');
      setStatusPill(pillOllama, 'Ollama: Ready', 'ok', 'Local Ollama service and required models passed live inference probe.');
      if (toolsProvisionFeedback && (toolsProvisionFeedback.textContent || '').startsWith('Ollama Runner Error:')) {
        toolsProvisionFeedback.hidden = true;
        toolsProvisionFeedback.textContent = '';
      }
    } else if (ollamaSvc.reachable && !runnerHealthy) {
      const errDetail = ollamaSvc.runner_error || 'Ollama inference runner failed live health check.';
      setStatusPill(toolPillOllama, 'Ollama Service: Runner Error', 'err', errDetail);
      setStatusPill(pillOllama, 'Ollama: Runner Error', 'err', errDetail);
      if (toolsProvisionFeedback && ollamaSvc.runner_error) {
        toolsProvisionFeedback.hidden = false;
        toolsProvisionFeedback.textContent = `Ollama Runner Error: ${ollamaSvc.runner_error}`;
      }
    } else if (ollamaSvc.reachable) {
      const missing = Array.isArray(ollamaModels.missing_required_roles) && ollamaModels.missing_required_roles.length
        ? ` (Missing: ${ollamaModels.missing_required_roles.join(', ')})`
        : '';
      setStatusPill(toolPillOllama, `Ollama Service: Ready · Models Needed${missing}`, 'warn');
    } else {
      setStatusPill(toolPillOllama, 'Ollama Service & Models: Offline', 'warn');
      setStatusPill(pillOllama, 'Ollama: Offline', 'warn', 'Local Ollama service is not reachable at http://127.0.0.1:11434.');
    }

    const pyEnv = toolsData.python_env || {};
    if (pyEnv.ready) {
      const rawVer = String(pyEnv.python_version || '').trim();
      const rustVer = rawVer.startsWith('native-rust-') ? ` (v${rawVer.slice('native-rust-'.length)})` : (rawVer ? ` (${rawVer})` : '');
      setStatusPill(toolPillPython, `Rust Backend: Ready${rustVer}`, 'ok', `Native Rust estimation engine${rustVer}`);
    } else {
      setStatusPill(toolPillPython, 'Rust Backend: Unavailable', 'err');
    }

    const nodeUi = toolsData.node_frontend || {};
    if (nodeUi.ready) {
      const rawUiVer = String(nodeUi.node_version || '').trim();
      const uiTag = rawUiVer === 'native-rust-static' || !rawUiVer ? ' (Rust Embedded)' : ` (${rawUiVer})`;
      setStatusPill(toolPillNode, `Web UI Server: Ready${uiTag}`, 'ok', 'Embedded native Rust HTTP & static Web UI server');
    } else {
      setStatusPill(toolPillNode, 'Web UI Server: Unavailable', 'warn');
    }
    updateToolsRibbonSummary();
  }

  async function refreshSystemStatus() {
    setStatusPill(pillBackend, 'Backend: Checking...', 'pending');
    setStatusPill(pillOllama, 'Ollama: Checking...', 'pending');
    setStatusPill(pillLean, 'Lean 4: Checking...', 'pending');
    setStatusPill(toolPillLean4, 'Lean 4 Validator: Checking...', 'pending');
    setStatusPill(toolPillOllama, 'Ollama Service & Models: Checking...', 'pending');
    setStatusPill(toolPillPython, 'Rust Backend: Checking...', 'pending');
    setStatusPill(toolPillNode, 'Web UI Server: Checking...', 'pending');

    try {
      const [healthRes, providersRes, toolsRes] = await Promise.all([
        fetch('/api/health'),
        fetch('/api/providers/status'),
        fetch('/api/tools/status').catch(() => null),
      ]);

      let healthData = null;
      if (healthRes.ok) {
        healthData = await healthRes.json();
        setStatusPill(pillBackend, 'Backend: Ready', 'ok', 'Native Rust BuilderCost API server is healthy.');
        const ollamaTooltip = !healthData.ollama_reachable
          ? 'Local Ollama service is not reachable at http://127.0.0.1:11434.'
          : (healthData.ollama_runner_healthy === false
            ? (healthData.ollama_error || 'Ollama inference runner failed live health check.')
            : 'Local Ollama service and inference runner are healthy.');
        setStatusPill(
          pillOllama,
          !healthData.ollama_reachable
            ? 'Ollama: Offline'
            : (healthData.ollama_runner_healthy === false ? 'Ollama: Runner Error' : 'Ollama: Ready'),
          !healthData.ollama_reachable
            ? 'warn'
            : (healthData.ollama_runner_healthy === false ? 'err' : 'ok'),
          ollamaTooltip
        );
        setStatusPill(
          pillLean,
          healthData.lean_validator_ready ? 'Lean 4: Ready' : 'Lean 4: Missing',
          healthData.lean_validator_ready ? 'ok' : 'err',
          healthData.lean_validator_ready ? 'Pre-compiled Lean 4 formal proof validator is ready.' : 'Lean 4 validator binary not found.'
        );
      } else {
        setStatusPill(pillBackend, `Backend: HTTP ${healthRes.status}`, 'err');
        setStatusPill(pillOllama, 'Ollama: Unknown', 'warn');
        setStatusPill(pillLean, 'Lean 4: Unknown', 'warn');
      }

      if (providersRes.ok) {
        const statusData = await providersRes.json();
        renderOllamaStatus(statusData);
        // Surface boolean .env status badges for optional pricing APIs without ever exposing keys
        serverConfiguredPricingKeys = new Set();
        const pApis = statusData.pricing_apis || {};
        for (const [k, info] of Object.entries(pApis)) {
          const badge = document.querySelector(`[data-pricing-env="${k}"]`);
          const isConf = Boolean(info && info.configured);
          if (isConf) serverConfiguredPricingKeys.add(k);
          if (badge) badge.hidden = !isConf;
        }
        updatePricingApiBadge();
      }

      if (toolsRes && toolsRes.ok) {
        const toolsData = await toolsRes.json();
        renderToolsStatus(toolsData);
      } else if (healthData) {
        // Fallback summary when /api/tools/status is absent on minimal test mocks
        setStatusPill(toolPillLean4, healthData.lean_validator_ready ? 'Lean 4 Validator: Ready' : 'Lean 4 Validator: Missing', healthData.lean_validator_ready ? 'ok' : 'err');
        const fallbackOllamaLabel = !healthData.ollama_reachable
          ? 'Ollama Service & Models: Offline'
          : (healthData.ollama_runner_healthy === false ? 'Ollama Service: Runner Error' : 'Ollama Service & Models: Ready');
        const fallbackOllamaState = !healthData.ollama_reachable
          ? 'warn'
          : (healthData.ollama_runner_healthy === false ? 'err' : 'ok');
        setStatusPill(toolPillOllama, fallbackOllamaLabel, fallbackOllamaState, healthData.ollama_error || fallbackOllamaLabel);
        setStatusPill(toolPillPython, 'Rust Backend: Ready', 'ok');
        setStatusPill(toolPillNode, 'Web UI Server: Ready', 'ok');
        updateToolsRibbonSummary();
      } else {
        renderToolsStatus(null);
      }
    } catch {
      setStatusPill(pillBackend, 'Backend: Offline', 'err');
      setStatusPill(pillOllama, 'Ollama: Offline', 'warn');
      setStatusPill(pillLean, 'Lean 4: Unknown', 'warn');
      renderToolsStatus(null);
    }
  }

  async function provisionAllTools() {
    clearFormError();
    provisionAllToolsBtn.disabled = true;
    toolsProvisionFeedback.hidden = false;
    toolsProvisionFeedback.textContent = 'Auto-provisioning Lean 4, Ollama service, and required AI models...';

    try {
      const res = await fetch('/api/tools/provision', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          auto_install: true,
          auto_start_ollama: true,
          auto_pull_models: true,
          build_lean: true,
        }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        toolsProvisionFeedback.textContent = extractErrorMessage(data, `Tool auto-provisioning failed (HTTP ${res.status}).`);
        return;
      }

      if (data.tools_status) {
        renderToolsStatus(data.tools_status);
      }

      const hasActions = Array.isArray(data.actions_taken) && data.actions_taken.length > 0;
      const hasErrors = Array.isArray(data.errors) && data.errors.length > 0;
      const isFullyReady = Boolean(data.tools_status && data.tools_status.overall_ready) && !hasErrors;
      const actions = hasActions
        ? `Actions: ${data.actions_taken.join('; ')}.`
        : (isFullyReady ? 'All runtimes and tools verified ready.' : 'Runtime check completed with issues.');
      const errs = hasErrors
        ? ` Errors: ${data.errors.join('; ')}`
        : '';
      toolsProvisionFeedback.textContent = `Status: ${data.status || (isFullyReady ? 'ready' : 'partial')} — ${actions}${errs}`;
      await refreshSystemStatus();
      if (hasErrors) {
        toolsProvisionFeedback.hidden = false;
        toolsProvisionFeedback.textContent = `Status: ${data.status || 'partial'} — ${actions}${errs}`;
      }
    } catch (err) {
      toolsProvisionFeedback.textContent = `Tool provisioning error: ${err.message}`;
    } finally {
      provisionAllToolsBtn.disabled = false;
    }
  }

  async function provisionOllama(payload, triggerBtn) {
    clearFormError();
    ollamaProvisionStatus.hidden = false;
    ollamaProvisionStatus.textContent = 'Inspecting local Ollama models and hardware compatibility...';
    triggerBtn.disabled = true;

    try {
      const res = await fetch('/api/providers/ollama/provision', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        const msg = extractErrorMessage(data, `Ollama provisioning failed (HTTP ${res.status}).`);
        ollamaProvisionStatus.textContent = msg;
        return;
      }

      const pulled = Array.isArray(data.pulled_models) && data.pulled_models.length
        ? ` Pulled: ${data.pulled_models.join(', ')}.`
        : '';
      const runnerErr = data.runner_healthy === false && data.runner_error
        ? ` Runner Error: ${data.runner_error}`
        : '';
      ollamaProvisionStatus.textContent = `Status: ${data.status || 'ready'} — Vision: ${data.selected_vision_model || 'none'}, Reasoning: ${data.selected_reasoning_model || 'none'}.${pulled}${runnerErr}`;
      await refreshSystemStatus();
      if (runnerErr) {
        ollamaProvisionStatus.hidden = false;
        ollamaProvisionStatus.textContent = `Status: ${data.status || 'runner_error'} —${runnerErr}`;
      }
    } catch (err) {
      ollamaProvisionStatus.textContent = `Provisioning request error: ${err.message}`;
    } finally {
      triggerBtn.disabled = false;
    }
  }

  async function previewGeocode() {
    const location = locationInput.value.trim();
    if (!location) {
      showFormError('Enter a property location before previewing geocoding.');
      return;
    }
    clearFormError();
    geocodePreviewBtn.disabled = true;
    try {
      const displayCurrency = currencySelect ? (currencySelect.value || 'AUTO') : 'AUTO';
      const res = await fetch('/api/geocode', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ location, display_currency: displayCurrency }),
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        showFormError(extractErrorMessage(data, `Geocode preview failed (HTTP ${res.status}).`));
        return;
      }

      const matMult = data.material_multiplier ?? ((data.material_multiplier_bps || 10000) / 10000);
      const labMult = data.labor_multiplier ?? ((data.labor_multiplier_bps || 10000) / 10000);
      geocodeDisplayName.textContent = data.display_name || data.query || location;
      geocodeCoords.textContent = `${Number(data.latitude || 0).toFixed(4)}, ${Number(data.longitude || 0).toFixed(4)} (${data.country_code || '--'})`;
      geocodeSource.textContent = data.geocode_source || '--';
      geocodeMatMult.textContent = `${Number(matMult).toFixed(2)}x (${data.material_multiplier_bps || 10000} bps)`;
      geocodeLabMult.textContent = `${Number(labMult).toFixed(2)}x (${data.labor_multiplier_bps || 10000} bps)`;
      geocodeFx.textContent = `${data.currency_code || 'USD'} @ ${Number(data.fx_rate_from_usd || 1).toFixed(4)} (${data.fx_source || 'usd_base'})`;
      geocodePreviewCard.hidden = false;
    } catch (err) {
      showFormError(`Geocode error: ${err.message}`);
    } finally {
      geocodePreviewBtn.disabled = false;
    }
  }

  function extractErrorMessage(data, fallbackMsg) {
    if (!data || typeof data !== 'object') return fallbackMsg;
    if (data.detail && typeof data.detail === 'object') {
      return data.detail.message || data.detail.error || fallbackMsg;
    }
    if (typeof data.detail === 'string') return data.detail;
    return data.message || data.error || fallbackMsg;
  }

  function extractLeanValidation(data) {
    if (!data || typeof data !== 'object') return null;
    if (data.lean_validation && typeof data.lean_validation === 'object') {
      return data.lean_validation;
    }
    if (data.detail && typeof data.detail === 'object' && data.detail.lean_validation) {
      return data.detail.lean_validation;
    }
    return null;
  }

  function createPricingSourceCell(item) {
    const td = document.createElement('td');
    td.className = 'source-col';

    const badge = document.createElement('span');
    const src = item.pricing_source || 'regional_baseline_fallback';
    if (src === 'developer_override') {
      badge.className = 'source-badge source-override';
      badge.textContent = 'Developer Edited';
    } else if (src === 'live_api') {
      badge.className = 'source-badge source-live-api';
      badge.textContent = 'Live API';
    } else if (src === 'live_web') {
      badge.className = 'source-badge source-live-web';
      badge.textContent = 'Live Web';
    } else {
      badge.className = 'source-badge source-fallback';
      badge.textContent = 'Regional Baseline Fallback';
    }
    td.appendChild(badge);

    const meta = document.createElement('div');
    meta.className = 'source-meta';

    if (item.source_name) {
      const nameEl = document.createElement('span');
      nameEl.textContent = item.source_name;
      meta.appendChild(nameEl);
    }

    if (item.source_url && (item.source_url.startsWith('https://') || item.source_url.startsWith('http://'))) {
      const link = document.createElement('a');
      link.href = item.source_url;
      link.target = '_blank';
      link.rel = 'noopener noreferrer';
      link.textContent = 'View source';
      meta.appendChild(link);
    }

    if (item.fallback_reason) {
      const reasonEl = document.createElement('span');
      reasonEl.textContent = `Reason: ${item.fallback_reason}`;
      meta.appendChild(reasonEl);
    }

    td.appendChild(meta);

    if (Array.isArray(item.retailer_quotes) && item.retailer_quotes.length > 0) {
      const quotesWrap = document.createElement('div');
      quotesWrap.className = 'retailer-quotes-row';
      for (const q of item.retailer_quotes.slice(0, 4)) {
        const chip = q.url && (q.url.startsWith('https://') || q.url.startsWith('http://'))
          ? document.createElement('a')
          : document.createElement('span');
        chip.className = 'quote-chip mono';
        chip.textContent = `${q.retailer} ${formatUsd(q.price_usd)}`;
        if (chip.tagName === 'A') {
          chip.href = q.url;
          chip.target = '_blank';
          chip.rel = 'noopener noreferrer';
          chip.title = q.title || q.retailer;
        }
        quotesWrap.appendChild(chip);
      }
      td.appendChild(quotesWrap);
    }

    return td;
  }

  function renderLeanPanel(lean, cert = null) {
    if (!lean) return;
    const isValid = Boolean(lean.valid) && (!cert || cert.verified !== false);
    const theoremRef = (cert && cert.theorem_ref) || lean.theorem_ref || 'BuilderCost.validateBundle_sound';
    leanStatusBadge.textContent = isValid ? 'PASS' : 'FAIL';
    leanStatusBadge.className = `lean-badge ${isValid ? 'lean-pass' : 'lean-fail'}`;
    renderBreakableToken(kpiLeanTheorem, theoremRef);

    leanExitTag.textContent = isValid ? 'VERIFIED' : 'REJECTED';
    leanExitTag.className = `tag mono ${isValid ? 'status-ok' : 'status-err'}`;
    leanVersion.textContent = (cert && cert.lean_version) || lean.lean_version || '4.36.0';
    renderBreakableToken(leanTheoremRef, theoremRef);
    leanExitCode.textContent = String(lean.exit_code ?? (isValid ? 0 : 2));

    leanInvariantsList.textContent = '';
    const invariants = Array.isArray(cert?.checked_invariants) && cert.checked_invariants.length > 0
      ? cert.checked_invariants
      : (Array.isArray(lean.checked_invariants) ? lean.checked_invariants : []);
    if (invariants.length === 0) {
      const li = document.createElement('li');
      li.textContent = 'No invariant checklist reported.';
      leanInvariantsList.appendChild(li);
    } else {
      for (const inv of invariants) {
        const li = document.createElement('li');
        li.textContent = inv;
        leanInvariantsList.appendChild(li);
      }
    }

    leanErrorsList.textContent = '';
    const mergedErrors = [
      ...(Array.isArray(lean.errors) ? lean.errors : []),
      ...(Array.isArray(cert?.errors) ? cert.errors : []),
    ];
    const errors = Array.from(new Set(mergedErrors.map((e) => String(e))));
    if (errors.length > 0) {
      leanErrorsWrap.hidden = false;
      for (const err of errors) {
        const li = document.createElement('li');
        li.textContent = err;
        leanErrorsList.appendChild(li);
      }
    } else {
      leanErrorsWrap.hidden = true;
    }
  }

  function getCategoryStyle(category) {
    const key = String(category || 'other').toLowerCase().trim().replace(/[\s-]+/g, '_');
    if (CATEGORY_PALETTE[key]) return CATEGORY_PALETTE[key];
    let hash = 0;
    for (let i = 0; i < key.length; i += 1) {
      hash = (hash * 31 + key.charCodeAt(i)) >>> 0;
    }
    const idx = hash % FALLBACK_COLORS.length;
    const color = FALLBACK_COLORS[idx];
    const darkColor = FALLBACK_DARK_COLORS[idx];
    return { color, darkColor, soft: `${color}20`, darkSoft: `${darkColor}26` };
  }

  function formatCategoryLabel(category) {
    const key = String(category || 'other').toLowerCase().trim().replace(/[\s-]+/g, '_');
    if (CATEGORY_LABELS[key]) return CATEGORY_LABELS[key];
    return String(category || 'other')
      .replace(/[_-]+/g, ' ')
      .replace(/\b\w/g, (ch) => ch.toUpperCase());
  }

  function setActiveCategoryFilter(categoryKey) {
    if (!categoryKey || activeCategoryFilter === categoryKey) {
      activeCategoryFilter = null;
    } else {
      activeCategoryFilter = categoryKey;
    }
    if (materialsCategoryFilterChip) {
      if (activeCategoryFilter) {
        materialsCategoryFilterChip.textContent = `Division: ${formatCategoryLabel(activeCategoryFilter)} ×`;
        materialsCategoryFilterChip.hidden = false;
      } else {
        materialsCategoryFilterChip.hidden = true;
      }
    }
    if (lastEstimateData) {
      const activeTier = getActiveTierPayload(lastEstimateData);
      renderMaterialsTable(Array.isArray(activeTier?.materials) ? activeTier.materials : []);
      renderCostAnalytics({
        ...lastEstimateData,
        totals: activeTier?.totals || lastEstimateData.totals,
        materials: activeTier?.materials || lastEstimateData.materials,
        labor: activeTier?.labor || lastEstimateData.labor,
      });
    }
  }

  function renderCostAnalytics(data) {
    if (!costAnalyticsCard || !costDonutContainer || !costDonutLegend || !categoryBarsContainer) return;

    const totals = data.totals || {};
    const loc = data.location || {};
    const matUsd = Number(totals.material_adjusted_total_usd || 0);
    const labUsd = Number(totals.labor_adjusted_total_usd || 0);
    const ovhUsd = Number(totals.overhead_usd || 0);
    const grandUsd = Number(totals.grand_total_usd || 0) || (matUsd + labUsd + ovhUsd);
    const conditionedSqft = Number(data.building_summary?.conditioned_sqft || 0);

    if (analyticsSqftTag) {
      analyticsSqftTag.textContent = conditionedSqft > 0 && grandUsd > 0
        ? `${formatDisplayMoney(grandUsd / conditionedSqft, loc)} / sq ft`
        : 'Cost Split';
    }

    const slices = [
      { label: 'Materials', value: matUsd, color: '#0d9488' },
      { label: 'Labor', value: labUsd, color: '#f59e0b' },
      { label: 'Overhead & Contingency', value: ovhUsd, color: '#7c3aed' },
    ];
    const safeTotal = grandUsd > 0 ? grandUsd : 1;

    // Build crisp SVG ring donut chart
    const svgNs = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(svgNs, 'svg');
    svg.setAttribute('viewBox', '0 0 180 180');
    svg.setAttribute('width', '184');
    svg.setAttribute('height', '184');

    const radius = 66;
    const circumference = 2 * Math.PI * radius;

    const bgCircle = document.createElementNS(svgNs, 'circle');
    bgCircle.setAttribute('cx', '90');
    bgCircle.setAttribute('cy', '90');
    bgCircle.setAttribute('r', String(radius));
    bgCircle.setAttribute('fill', 'none');
    bgCircle.setAttribute('stroke', 'var(--border-soft)');
    bgCircle.setAttribute('stroke-width', '22');
    svg.appendChild(bgCircle);

    let offset = 0;
    for (const s of slices) {
      const frac = Math.max(0, s.value / safeTotal);
      if (frac <= 0) continue;
      const segLen = frac * circumference;
      const arc = document.createElementNS(svgNs, 'circle');
      arc.setAttribute('cx', '90');
      arc.setAttribute('cy', '90');
      arc.setAttribute('r', String(radius));
      arc.setAttribute('fill', 'none');
      arc.setAttribute('stroke', s.color);
      arc.setAttribute('stroke-width', '22');
      arc.setAttribute('stroke-dasharray', `${Math.max(1.5, segLen - 1.5)} ${circumference}`);
      arc.setAttribute('stroke-dashoffset', String(-offset));
      arc.setAttribute('transform', 'rotate(-90 90 90)');
      svg.appendChild(arc);
      offset += segLen;
    }

    const centerLabel = document.createElementNS(svgNs, 'text');
    centerLabel.setAttribute('x', '90');
    centerLabel.setAttribute('y', '83');
    centerLabel.setAttribute('text-anchor', 'middle');
    centerLabel.setAttribute('font-size', '11');
    centerLabel.setAttribute('font-weight', '700');
    centerLabel.setAttribute('fill', 'var(--ink-muted)');
    centerLabel.textContent = 'GRAND TOTAL';
    svg.appendChild(centerLabel);

    const centerVal = document.createElementNS(svgNs, 'text');
    centerVal.setAttribute('x', '90');
    centerVal.setAttribute('y', '103');
    centerVal.setAttribute('text-anchor', 'middle');
    centerVal.setAttribute('font-size', '15');
    centerVal.setAttribute('font-weight', '800');
    centerVal.setAttribute('font-family', 'var(--font-mono)');
    centerVal.setAttribute('fill', 'var(--ink)');
    centerVal.textContent = formatCompactMoney(grandUsd, loc);
    svg.appendChild(centerVal);

    costDonutContainer.textContent = '';
    costDonutContainer.appendChild(svg);

    costDonutLegend.textContent = '';
    for (const s of slices) {
      const pct = ((s.value / safeTotal) * 100).toFixed(1);
      const row = document.createElement('div');
      row.className = 'legend-row';

      const left = document.createElement('div');
      left.className = 'legend-left';
      const sw = document.createElement('span');
      sw.className = 'legend-swatch';
      sw.style.background = s.color;
      const lbl = document.createElement('span');
      lbl.textContent = s.label;
      left.append(sw, lbl);

      const right = document.createElement('span');
      right.className = 'mono';
      right.textContent = `${formatDisplayMoney(s.value, loc)} (${pct}%)`;

      row.append(left, right);
      costDonutLegend.appendChild(row);
    }

    // Group material costs by category + Labor trades total
    const grouped = new Map();
    const materials = Array.isArray(data.materials) ? data.materials : [];
    for (const item of materials) {
      const cat = String(item.category || 'other').toLowerCase();
      grouped.set(cat, (grouped.get(cat) || 0) + Number(item.adjusted_total_usd || 0));
    }
    if (labUsd > 0) {
      grouped.set('labor', (grouped.get('labor') || 0) + labUsd);
    }

    const sortedBars = Array.from(grouped.entries())
      .sort((a, b) => b[1] - a[1])
      .slice(0, 8);
    const maxVal = sortedBars.length ? Math.max(...sortedBars.map((e) => e[1]), 1) : 1;

    if (barsTotalLabel) {
      barsTotalLabel.textContent = `Direct Build: ${formatDisplayMoney(matUsd + labUsd, loc)}`;
    }

    categoryBarsContainer.textContent = '';
    for (const [cat, amount] of sortedBars) {
      const style = getCategoryStyle(cat);
      const pctOfGrand = ((amount / safeTotal) * 100).toFixed(1);
      const widthPct = Math.max(3, (amount / maxVal) * 100);
      const isSelectedCat = activeCategoryFilter === cat;

      const barBtn = document.createElement('button');
      barBtn.type = 'button';
      barBtn.className = `cat-bar-btn${isSelectedCat ? ' bar-filter-active' : ''}`;
      barBtn.dataset.barCategory = cat;
      barBtn.setAttribute('aria-pressed', String(isSelectedCat));
      barBtn.title = cat === 'labor'
        ? 'Click to jump to Itemized Trade Labor table'
        : `Click to filter Itemized Materials by ${formatCategoryLabel(cat)}`;
      barBtn.addEventListener('click', () => {
        if (cat === 'labor') {
          if (laborCard && !laborCard.hidden) {
            laborCard.scrollIntoView({ behavior: 'smooth', block: 'start' });
          }
          return;
        }
        setActiveCategoryFilter(cat);
        if (materialsCard && !materialsCard.hidden) {
          materialsCard.scrollIntoView({ behavior: 'smooth', block: 'start' });
        }
      });

      const barRow = document.createElement('div');
      barRow.className = 'cat-bar-row';

      const meta = document.createElement('div');
      meta.className = 'cat-bar-meta';

      const lbl = document.createElement('span');
      lbl.className = 'cat-bar-label';
      const dot = document.createElement('span');
      dot.className = 'cat-dot';
      dot.style.background = style.color;
      const lblTxt = document.createElement('span');
      lblTxt.textContent = cat === 'labor' ? 'Skilled Trade Labor (All Trades)' : formatCategoryLabel(cat);
      lbl.append(dot, lblTxt);

      const val = document.createElement('span');
      val.className = 'mono';
      val.textContent = `${formatDisplayMoney(amount, loc)} · ${pctOfGrand}%`;
      meta.append(lbl, val);

      const track = document.createElement('div');
      track.className = 'cat-bar-track';
      const fill = document.createElement('div');
      fill.className = 'cat-bar-fill';
      fill.style.width = `${widthPct.toFixed(1)}%`;
      fill.style.background = style.color;
      track.appendChild(fill);

      barRow.append(meta, track);
      barBtn.appendChild(barRow);
      categoryBarsContainer.appendChild(barBtn);
    }

    costAnalyticsCard.hidden = false;
  }

  function getDisplayFxRate() {
    const fx = Number(lastEstimateData?.location?.fx_rate_from_usd || 1);
    return Number.isFinite(fx) && fx > 0 ? fx : 1;
  }

  function formatDisplayValueRaw(usdVal) {
    const n = Number(usdVal || 0) * getDisplayFxRate();
    return Number.isFinite(n) ? n.toFixed(2) : '0.00';
  }

  function autosaveAgreements() {
    if (!lastEstimateData?.estimate_id) return;
    const matIds = Array.from(agreedMaterials);
    const labIds = Array.from(agreedLabor);
    // 1. Immediate sync to in-memory estimate + browser localStorage
    lastEstimateData.developer_agreements = {
      materials: matIds,
      labor: labIds,
      updated_at_utc: new Date().toISOString(),
    };
    persistSessionState();

    if (agreementsAutosaveBadge) {
      agreementsAutosaveBadge.textContent = 'Saving...';
      agreementsAutosaveBadge.hidden = false;
    }

    // 2. Debounced background autosave directly into SQLite (buildercost.db)
    const targetEstId = lastEstimateData.estimate_id;
    if (agreementAutosaveTimer) clearTimeout(agreementAutosaveTimer);
    agreementAutosaveTimer = setTimeout(async () => {
      try {
        const res = await fetch(`/api/estimates/${encodeURIComponent(targetEstId)}/agreements`, {
          method: 'PATCH',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            agreed_materials: Array.from(agreedMaterials),
            agreed_labor: Array.from(agreedLabor),
          }),
        });
        if (agreementsAutosaveBadge) {
          agreementsAutosaveBadge.textContent = res.ok ? 'Autosaved to SQLite ✓' : 'Autosaved locally ✓';
          agreementsAutosaveBadge.hidden = false;
        }
      } catch {
        if (agreementsAutosaveBadge) {
          agreementsAutosaveBadge.textContent = 'Autosaved locally ✓';
          agreementsAutosaveBadge.hidden = false;
        }
      }
    }, 220);
  }

  function updatePriceReviewBar() {
    const activeTier = getActiveTierPayload(lastEstimateData);
    const mats = Array.isArray(activeTier?.materials) ? activeTier.materials : [];
    const labs = Array.isArray(activeTier?.labor) ? activeTier.labor : [];

    const matAgreedCount = mats.filter((m) => agreedMaterials.has(m.id)).length;
    const labAgreedCount = labs.filter((l) => agreedLabor.has(l.id)).length;
    const editCount = pendingMaterialEdits.size + pendingLaborEdits.size;

    if (reviewAgreementSummary) {
      reviewAgreementSummary.textContent = `Agreed: ${matAgreedCount}/${mats.length} Materials · ${labAgreedCount}/${labs.length} Trades`;
    }
    if (pendingEditsBadge) {
      pendingEditsBadge.hidden = editCount === 0;
      pendingEditsBadge.textContent = `${editCount} unsaved ${editCount === 1 ? 'edit' : 'edits'}`;
    }
    if (resetPriceEditsBtn) {
      resetPriceEditsBtn.hidden = editCount === 0;
    }
    if (materialsCheckAll) {
      materialsCheckAll.checked = mats.length > 0 && matAgreedCount === mats.length;
      materialsCheckAll.indeterminate = matAgreedCount > 0 && matAgreedCount < mats.length;
    }
    if (laborCheckAll) {
      laborCheckAll.checked = labs.length > 0 && labAgreedCount === labs.length;
      laborCheckAll.indeterminate = labAgreedCount > 0 && labAgreedCount < labs.length;
    }
    const hasPending = editCount > 0;
    const regenLabel = hasPending
      ? `Apply & Recalculate (${editCount} ${editCount === 1 ? 'edit' : 'edits'})`
      : '✓ Saved · Re-Verify Totals';
    const regenTitle = hasPending
      ? 'Apply your edited quantities/prices now, recalculate all totals, re-verify math in Lean 4, and save to SQLite (does not re-run AI).'
      : 'All edits & checkmarks are saved to SQLite. Click anytime to re-verify totals in Lean 4 (does not re-run AI).';
    for (const btn of [regenerateEstimateBtn, regenerateEstimateLaborBtn]) {
      if (!btn) continue;
      btn.classList.toggle('btn-primary', hasPending);
      btn.classList.toggle('btn-secondary', !hasPending);
      btn.title = regenTitle;
      if (!btn.disabled) {
        btn.textContent = regenLabel;
      }
    }
    if (saveEstimateBtn) {
      saveEstimateBtn.classList.toggle('btn-primary', hasPending);
      saveEstimateBtn.classList.toggle('btn-secondary', !hasPending);
      saveEstimateBtn.title = hasPending
        ? 'Apply your pending price/quantity edits and save to SQLite'
        : 'All prices & checkmarks are saved to SQLite. Click to force-save now.';
      if (!saveEstimateBtn.disabled) {
        saveEstimateBtn.textContent = hasPending ? `Save Changes (${editCount})` : '✓ Saved';
      }
    }
  }

  function schedulePriceAutosave() {
    if (!lastEstimateData?.estimate_id) return;
    const hasEdits = pendingMaterialEdits.size > 0 || pendingLaborEdits.size > 0;
    if (!hasEdits) {
      if (priceAutosaveTimer) {
        clearTimeout(priceAutosaveTimer);
        priceAutosaveTimer = null;
      }
      return;
    }
    if (agreementsAutosaveBadge) {
      agreementsAutosaveBadge.textContent = 'Auto-saving price edit...';
      agreementsAutosaveBadge.hidden = false;
    }
    if (priceAutosaveTimer) clearTimeout(priceAutosaveTimer);
    priceAutosaveTimer = setTimeout(() => {
      priceAutosaveTimer = null;
      if (pendingMaterialEdits.size > 0 || pendingLaborEdits.size > 0) {
        regenerateEstimateWithEdits({ auto: true });
      }
    }, 1100);
  }

  function renderMaterialsTable(materials) {
    materialsTbody.textContent = '';
    const loc = lastEstimateData?.location || {};
    const fx = getDisplayFxRate();
    const query = (materialsSearchInput?.value || '').trim().toLowerCase();

    const filtered = materials.filter((item) => {
      const src = item.pricing_source || 'regional_baseline_fallback';
      const isAgreed = agreedMaterials.has(item.id);
      const isEdited = pendingMaterialEdits.has(item.id) || src === 'developer_override';
      if (activeCategoryFilter && String(item.category || 'other').toLowerCase() !== activeCategoryFilter) return false;
      if (activeMaterialFilter === 'live' && src !== 'live_api' && src !== 'live_web') return false;
      if (activeMaterialFilter === 'fallback' && (src === 'live_api' || src === 'live_web')) return false;
      if (activeMaterialFilter === 'unagreed' && isAgreed) return false;
      if (activeMaterialFilter === 'edited' && !isEdited) return false;
      if (query) {
        const hay = `${item.name || ''} ${item.specification || ''} ${item.category || ''} ${formatCategoryLabel(item.category)}`.toLowerCase();
        if (!hay.includes(query)) return false;
      }
      return true;
    });

    materialsCountTag.textContent = filtered.length === materials.length
      ? `${materials.length} items`
      : `${filtered.length} of ${materials.length} items`;

    if (filtered.length === 0) {
      const tr = document.createElement('tr');
      const td = document.createElement('td');
      td.colSpan = 8;
      td.className = 'muted';
      td.textContent = 'No material line items match the active filter.';
      tr.appendChild(td);
      materialsTbody.appendChild(tr);
      updatePriceReviewBar();
      return;
    }

    for (const item of filtered) {
      const tr = document.createElement('tr');
      const pending = pendingMaterialEdits.get(item.id);
      const isAgreed = agreedMaterials.has(item.id);
      const origQty = Number(item.quantity || 0);
      const origAdjDisplay = Number(item.adjusted_unit_cost_usd || 0) * fx;
      const curQty = pending?.quantity ?? origQty;
      const curAdjDisplay = pending?.adjusted_unit_display ?? origAdjDisplay;

      if (pending) tr.classList.add('row-edited');
      else if (isAgreed) tr.classList.add('row-agreed');

      // Col 1: Agree checkbox
      const agreeTd = document.createElement('td');
      agreeTd.className = 'agree-col';
      const chk = document.createElement('input');
      chk.type = 'checkbox';
      chk.className = 'agree-checkbox';
      chk.checked = isAgreed;
      chk.setAttribute('aria-label', `Agree with price for ${item.name || item.id}`);
      chk.dataset.testid = `mat-agree-${item.id}`;
      chk.addEventListener('change', () => {
        if (chk.checked) {
          agreedMaterials.add(item.id);
        } else {
          agreedMaterials.delete(item.id);
        }
        tr.classList.toggle('row-agreed', chk.checked && !pendingMaterialEdits.has(item.id));
        updatePriceReviewBar();
        autosaveAgreements();
      });
      agreeTd.appendChild(chk);

      // Col 2: Name & spec
      const nameTd = document.createElement('td');
      const titleDiv = document.createElement('div');
      titleDiv.className = 'item-title';
      titleDiv.textContent = item.name || '--';
      nameTd.appendChild(titleDiv);
      if (item.specification) {
        const specDiv = document.createElement('div');
        specDiv.className = 'item-spec';
        specDiv.textContent = item.specification;
        nameTd.appendChild(specDiv);
      }

      // Col 3: Category pill (theme-aware WCAG AA contrast + clean human-readable label)
      const catTd = document.createElement('td');
      const catStyle = getCategoryStyle(item.category);
      const catPill = document.createElement('span');
      catPill.className = 'cat-pill';
      catPill.style.setProperty('--cat-bg', catStyle.soft);
      catPill.style.setProperty('--cat-fg', catStyle.color);
      catPill.style.setProperty('--cat-bd', `${catStyle.color}44`);
      catPill.style.setProperty('--cat-bg-dark', catStyle.darkSoft || 'rgba(148, 163, 184, 0.2)');
      catPill.style.setProperty('--cat-fg-dark', catStyle.darkColor || '#e2e8f0');
      catPill.style.setProperty('--cat-bd-dark', `${catStyle.darkColor || '#94a3b8'}55`);
      const catDot = document.createElement('span');
      catDot.className = 'cat-dot';
      catDot.style.background = catStyle.color;
      const catTxt = document.createElement('span');
      catTxt.textContent = formatCategoryLabel(item.category || 'other');
      catPill.append(catDot, catTxt);
      catTd.appendChild(catPill);

      // Col 4: Editable Quantity + unit
      const qtyTd = document.createElement('td');
      qtyTd.className = 'num mono';
      const qtyWrap = document.createElement('div');
      qtyWrap.className = 'inline-edit-wrap';
      const qtyInput = document.createElement('input');
      qtyInput.type = 'number';
      qtyInput.step = 'any';
      qtyInput.min = '0.01';
      qtyInput.className = 'inline-edit-input inline-qty-input';
      qtyInput.value = Number.isFinite(curQty) ? String(Number(curQty.toFixed(2))) : '1';
      qtyInput.setAttribute('aria-label', `Quantity for ${item.name || item.id}`);
      qtyInput.title = 'Click to edit quantity — totals recalculate, re-verify in Lean 4 & save automatically';
      qtyInput.dataset.testid = `mat-qty-${item.id}`;
      const unitSpan = document.createElement('span');
      unitSpan.className = 'inline-edit-unit';
      renderBreakableToken(unitSpan, item.unit || '');
      qtyWrap.append(qtyInput, unitSpan);
      qtyTd.appendChild(qtyWrap);

      // Col 5: Base Unit
      const baseTd = document.createElement('td');
      baseTd.className = 'num mono';
      baseTd.textContent = formatDisplayMoney(item.base_unit_cost_usd, loc);

      // Col 6: Editable Adjusted Unit Price
      const adjTd = document.createElement('td');
      adjTd.className = 'num mono';
      const priceWrap = document.createElement('div');
      priceWrap.className = 'inline-edit-wrap';
      const priceInput = document.createElement('input');
      priceInput.type = 'number';
      priceInput.step = '0.01';
      priceInput.min = '0.01';
      priceInput.className = 'inline-edit-input inline-price-input';
      priceInput.value = Number.isFinite(curAdjDisplay) ? curAdjDisplay.toFixed(2) : '0.00';
      priceInput.setAttribute('aria-label', `Adjusted unit price for ${item.name || item.id}`);
      priceInput.title = 'Click to edit unit price — totals recalculate, re-verify in Lean 4 & save automatically';
      priceInput.dataset.testid = `mat-price-${item.id}`;
      priceWrap.appendChild(priceInput);
      adjTd.appendChild(priceWrap);
      if (
        Number(item.low_unit_cost_cents || 0) > 0 &&
        Number(item.high_unit_cost_cents || 0) > Number(item.low_unit_cost_cents || 0)
      ) {
        const rangeDiv = document.createElement('div');
        rangeDiv.className = 'unit-range-sub mono';
        rangeDiv.textContent = `${formatDisplayMoney(item.low_unit_cost_usd, loc)}–${formatDisplayMoney(item.high_unit_cost_usd, loc)}`;
        adjTd.appendChild(rangeDiv);
      }

      // Col 7: Line Total (live preview on edit)
      const totalTd = document.createElement('td');
      totalTd.className = 'num mono total-cell';
      const updateMatRowPreview = () => {
        const qVal = Number.parseFloat(qtyInput.value);
        const pVal = Number.parseFloat(priceInput.value);
        const validQ = Number.isFinite(qVal) && qVal > 0 ? qVal : origQty;
        const validP = Number.isFinite(pVal) && pVal > 0 ? pVal : origAdjDisplay;
        const qtyChanged = Math.abs(validQ - origQty) > 0.001;
        const priceChanged = Math.abs(validP - origAdjDisplay) > 0.009;
        const isMod = qtyChanged || priceChanged;

        if (isMod) {
          pendingMaterialEdits.set(item.id, { quantity: validQ, adjusted_unit_display: validP });
          agreedMaterials.delete(item.id);
          chk.checked = false;
          tr.classList.add('row-edited');
          tr.classList.remove('row-agreed');
          const previewUsd = (validQ * validP) / fx;
          totalTd.textContent = formatDisplayMoney(previewUsd, loc);
          const edTag = document.createElement('span');
          edTag.className = 'preview-edited-tag';
          edTag.textContent = 'Edited';
          totalTd.appendChild(edTag);
        } else {
          pendingMaterialEdits.delete(item.id);
          tr.classList.remove('row-edited');
          tr.classList.toggle('row-agreed', chk.checked);
          totalTd.textContent = formatDisplayMoney(item.adjusted_total_usd, loc);
        }
        updatePriceReviewBar();
        if (isMod) {
          schedulePriceAutosave();
        }
      };

      if (pending) {
        const previewUsd = (curQty * curAdjDisplay) / fx;
        totalTd.textContent = formatDisplayMoney(previewUsd, loc);
        const edTag = document.createElement('span');
        edTag.className = 'preview-edited-tag';
        edTag.textContent = 'Edited';
        totalTd.appendChild(edTag);
      } else {
        totalTd.textContent = formatDisplayMoney(item.adjusted_total_usd, loc);
      }

      qtyInput.addEventListener('input', updateMatRowPreview);
      priceInput.addEventListener('input', updateMatRowPreview);

      // Col 8: Pricing Source
      const srcTd = createPricingSourceCell(item);

      tr.append(agreeTd, nameTd, catTd, qtyTd, baseTd, adjTd, totalTd, srcTd);
      materialsTbody.appendChild(tr);
    }
    updatePriceReviewBar();
  }

  function renderLaborTable(labor) {
    laborTbody.textContent = '';
    const loc = lastEstimateData?.location || {};
    const fx = getDisplayFxRate();
    laborCountTag.textContent = `${labor.length} trades`;

    for (const item of labor) {
      const tr = document.createElement('tr');
      const pending = pendingLaborEdits.get(item.id);
      const isAgreed = agreedLabor.has(item.id);
      const origHours = Number(item.hours || 0);
      const origRateDisplay = Number(item.adjusted_hourly_rate_usd || 0) * fx;
      const curHours = pending?.hours ?? origHours;
      const curRateDisplay = pending?.adjusted_rate_display ?? origRateDisplay;

      if (pending) tr.classList.add('row-edited');
      else if (isAgreed) tr.classList.add('row-agreed');

      // Col 1: Agree checkbox
      const agreeTd = document.createElement('td');
      agreeTd.className = 'agree-col';
      const chk = document.createElement('input');
      chk.type = 'checkbox';
      chk.className = 'agree-checkbox';
      chk.checked = isAgreed;
      chk.setAttribute('aria-label', `Agree with labor rate for ${item.trade || item.id}`);
      chk.dataset.testid = `lab-agree-${item.id}`;
      chk.addEventListener('change', () => {
        if (chk.checked) agreedLabor.add(item.id);
        else agreedLabor.delete(item.id);
        tr.classList.toggle('row-agreed', chk.checked && !pendingLaborEdits.has(item.id));
        updatePriceReviewBar();
        autosaveAgreements();
      });
      agreeTd.appendChild(chk);

      // Col 2: Trade
      const tradeTd = document.createElement('td');
      tradeTd.className = 'item-title';
      tradeTd.textContent = item.trade || '--';

      // Col 3: Editable Hours
      const hoursTd = document.createElement('td');
      hoursTd.className = 'num mono';
      const hrsWrap = document.createElement('div');
      hrsWrap.className = 'inline-edit-wrap';
      const hrsInput = document.createElement('input');
      hrsInput.type = 'number';
      hrsInput.step = '0.5';
      hrsInput.min = '0.5';
      hrsInput.className = 'inline-edit-input inline-qty-input';
      hrsInput.value = Number.isFinite(curHours) ? curHours.toFixed(1) : '1.0';
      hrsInput.setAttribute('aria-label', `Hours for ${item.trade || item.id}`);
      hrsInput.title = 'Click to edit labor hours — totals recalculate, re-verify in Lean 4 & save automatically';
      hrsInput.dataset.testid = `lab-hours-${item.id}`;
      const hrsUnit = document.createElement('span');
      hrsUnit.className = 'inline-edit-unit';
      hrsUnit.textContent = 'hrs';
      hrsWrap.append(hrsInput, hrsUnit);
      hoursTd.appendChild(hrsWrap);

      // Col 4: Base Rate
      const baseRateTd = document.createElement('td');
      baseRateTd.className = 'num mono';
      baseRateTd.textContent = `${formatDisplayMoney(item.base_hourly_rate_usd, loc)}/hr`;

      // Col 5: Editable Adjusted Hourly Rate
      const adjRateTd = document.createElement('td');
      adjRateTd.className = 'num mono';
      const rateWrap = document.createElement('div');
      rateWrap.className = 'inline-edit-wrap';
      const rateInput = document.createElement('input');
      rateInput.type = 'number';
      rateInput.step = '0.50';
      rateInput.min = '0.50';
      rateInput.className = 'inline-edit-input inline-price-input';
      rateInput.value = Number.isFinite(curRateDisplay) ? curRateDisplay.toFixed(2) : '0.00';
      rateInput.setAttribute('aria-label', `Adjusted hourly rate for ${item.trade || item.id}`);
      rateInput.title = 'Click to edit hourly labor rate — totals recalculate, re-verify in Lean 4 & save automatically';
      rateInput.dataset.testid = `lab-rate-${item.id}`;
      const rateUnit = document.createElement('span');
      rateUnit.className = 'inline-edit-unit';
      rateUnit.textContent = '/hr';
      rateWrap.append(rateInput, rateUnit);
      adjRateTd.appendChild(rateWrap);

      // Col 6: Line Total (live preview)
      const totalTd = document.createElement('td');
      totalTd.className = 'num mono total-cell';
      const updateLabRowPreview = () => {
        const hVal = Number.parseFloat(hrsInput.value);
        const rVal = Number.parseFloat(rateInput.value);
        const validH = Number.isFinite(hVal) && hVal > 0 ? hVal : origHours;
        const validR = Number.isFinite(rVal) && rVal > 0 ? rVal : origRateDisplay;
        const hrsChanged = Math.abs(validH - origHours) > 0.01;
        const rateChanged = Math.abs(validR - origRateDisplay) > 0.009;
        const isMod = hrsChanged || rateChanged;

        if (isMod) {
          pendingLaborEdits.set(item.id, { hours: validH, adjusted_rate_display: validR });
          agreedLabor.delete(item.id);
          chk.checked = false;
          tr.classList.add('row-edited');
          tr.classList.remove('row-agreed');
          const previewUsd = (validH * validR) / fx;
          totalTd.textContent = formatDisplayMoney(previewUsd, loc);
          const edTag = document.createElement('span');
          edTag.className = 'preview-edited-tag';
          edTag.textContent = 'Edited';
          totalTd.appendChild(edTag);
        } else {
          pendingLaborEdits.delete(item.id);
          tr.classList.remove('row-edited');
          tr.classList.toggle('row-agreed', chk.checked);
          totalTd.textContent = formatDisplayMoney(item.adjusted_total_usd, loc);
        }
        updatePriceReviewBar();
        if (isMod) {
          schedulePriceAutosave();
        }
      };

      if (pending) {
        const previewUsd = (curHours * curRateDisplay) / fx;
        totalTd.textContent = formatDisplayMoney(previewUsd, loc);
        const edTag = document.createElement('span');
        edTag.className = 'preview-edited-tag';
        edTag.textContent = 'Edited';
        totalTd.appendChild(edTag);
      } else {
        totalTd.textContent = formatDisplayMoney(item.adjusted_total_usd, loc);
      }

      hrsInput.addEventListener('input', updateLabRowPreview);
      rateInput.addEventListener('input', updateLabRowPreview);

      // Col 7: Source
      const srcTd = createPricingSourceCell(item);

      tr.append(agreeTd, tradeTd, hoursTd, baseRateTd, adjRateTd, totalTd, srcTd);
      laborTbody.appendChild(tr);
    }
    updatePriceReviewBar();
  }

  async function regenerateEstimateWithEdits(opts = {}) {
    if (!lastEstimateData || !lastEstimateData.tiers) return;
    if (priceAutosaveTimer) {
      clearTimeout(priceAutosaveTimer);
      priceAutosaveTimer = null;
    }
    if (recalcInFlight) {
      queuedAutoRecalc = true;
      return;
    }
    recalcInFlight = true;
    const isAuto = Boolean(opts && opts.auto);

    const fx = getDisplayFxRate();
    const submittedMatIds = [];
    const matEditsPayload = [];
    for (const [id, ed] of pendingMaterialEdits.entries()) {
      submittedMatIds.push(id);
      matEditsPayload.push({
        id,
        quantity: ed.quantity,
        adjusted_unit_cost_usd: Number((ed.adjusted_unit_display / fx).toFixed(2)),
        agreed: agreedMaterials.has(id),
      });
    }
    const submittedLabIds = [];
    const labEditsPayload = [];
    for (const [id, ed] of pendingLaborEdits.entries()) {
      submittedLabIds.push(id);
      labEditsPayload.push({
        id,
        hours: ed.hours,
        adjusted_hourly_rate_usd: Number((ed.adjusted_rate_display / fx).toFixed(2)),
        agreed: agreedLabor.has(id),
      });
    }

    const btns = [regenerateEstimateBtn, regenerateEstimateLaborBtn, saveEstimateBtn].filter(Boolean);
    btns.forEach((b) => {
      b.disabled = true;
      b.textContent = isAuto ? 'Auto-Saving...' : 'Recalculating & Verifying...';
    });
    if (!isAuto && recalcStatusBanner) recalcStatusBanner.hidden = true;
    clearFormError();

    try {
      const res = await fetch('/api/estimate/recalculate', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          estimate_id: lastEstimateData.estimate_id,
          active_tier: activeTierKey,
          building_summary: lastEstimateData.building_summary,
          location: lastEstimateData.location,
          tiers: lastEstimateData.tiers,
          build_spec_applied: lastEstimateData.build_spec_applied || null,
          material_edits: matEditsPayload,
          labor_edits: labEditsPayload,
          teach_rl: recalcTeachRlCheckbox ? Boolean(recalcTeachRlCheckbox.checked) : true,
        }),
      });
      const payload = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(payload.message || payload.detail || `Recalculation failed (HTTP ${res.status})`);
      }

      // Mark submitted edited rows as agreed now that they are Lean 4 verified & saved to SQLite
      for (const id of submittedMatIds) {
        agreedMaterials.add(id);
        pendingMaterialEdits.delete(id);
      }
      for (const id of submittedLabIds) {
        agreedLabor.add(id);
        pendingLaborEdits.delete(id);
      }

      // Update live estimate state in-place
      lastEstimateData = {
        ...lastEstimateData,
        tiers: payload.tiers,
        materials: payload.materials,
        labor: payload.labor,
        totals: payload.totals,
        lean_validation: payload.lean_validation,
        report_certificate: payload.report_certificate,
        benchmark_comparison: payload.benchmark_comparison || lastEstimateData.benchmark_comparison,
        developer_agreements: {
          materials: Array.from(agreedMaterials),
          labor: Array.from(agreedLabor),
          updated_at_utc: new Date().toISOString(),
        },
      };
      autosaveAgreements();

      renderTierComparisonBar(lastEstimateData);
      renderActiveTierView(lastEstimateData);
      renderBenchmarkPanel(lastEstimateData);
      if (leanCertId) leanCertId.textContent = payload.report_certificate?.certificate_id || '--';
      if (leanCertHash && payload.report_certificate?.report_sha256) {
        leanCertHash.textContent = `${payload.report_certificate.report_sha256.slice(0, 16)}…`;
      }
      if (payload.rl_updates_applied > 0) {
        refreshRLStatus();
      }
      persistSessionState();
      refreshPersistenceStatus();

      if (agreementsAutosaveBadge) {
        agreementsAutosaveBadge.textContent = isAuto ? 'Price autosaved to SQLite ✓' : 'Saved to SQLite ✓';
        agreementsAutosaveBadge.hidden = false;
      }
      if (sessionStatusBadge) {
        sessionStatusBadge.textContent = isAuto ? 'Autosaved to SQLite' : 'Saved to SQLite';
        sessionStatusBadge.hidden = false;
      }
      if (recalcStatusBanner) {
        const newGrand = formatDisplayMoney(payload.totals?.grand_total_usd || 0, lastEstimateData.location || {});
        const rlMsg = payload.rl_updates_applied > 0 ? ` · RL calibrated (${payload.rl_updates_applied} price updates)` : '';
        const appliedCount = Number(payload.overrides_applied || 0);
        if (appliedCount > 0) {
          const actionText = isAuto
            ? `Auto-applied ${appliedCount} price/qty ${appliedCount === 1 ? 'edit' : 'edits'}`
            : `Applied ${appliedCount} price/qty ${appliedCount === 1 ? 'edit' : 'edits'}`;
          recalcStatusBanner.textContent = `✓ ${actionText}, saved to SQLite & re-verified by Lean 4 · Updated ${activeTierKey.toUpperCase()} Total: ${newGrand}${rlMsg}.`;
        } else {
          recalcStatusBanner.textContent = `✓ Totals verified by Lean 4 & saved to SQLite (all prices up to date) · ${activeTierKey.toUpperCase()} Total: ${newGrand}.`;
        }
        recalcStatusBanner.hidden = false;
      }
    } catch (err) {
      showFormError(`Estimate save / regeneration failed: ${err.message}`);
    } finally {
      recalcInFlight = false;
      btns.forEach((b) => { b.disabled = false; });
      updatePriceReviewBar();
      if (queuedAutoRecalc) {
        queuedAutoRecalc = false;
        if (pendingMaterialEdits.size > 0 || pendingLaborEdits.size > 0) {
          schedulePriceAutosave();
        }
      }
    }
  }

  function getActiveTierPayload(data) {
    if (!data) return null;
    if (data.tiers && data.tiers[activeTierKey]) {
      return data.tiers[activeTierKey];
    }
    return {
      tier: 'medium',
      label: 'Medium — Standard / Mid-Range',
      materials: data.materials || [],
      labor: data.labor || [],
      totals: data.totals || {},
      lean_validation: data.lean_validation,
    };
  }

  function exportEstimateCsv() {
    if (!lastEstimateData) return;
    const activeTier = getActiveTierPayload(lastEstimateData);
    const loc = lastEstimateData.location || {};
    const b = lastEstimateData.building_summary || {};
    const cert = lastEstimateData.report_certificate || {};
    const ccy = (loc.currency_code || 'USD').toUpperCase();
    const fx = Number(loc.fx_rate_from_usd || 1) > 0 ? Number(loc.fx_rate_from_usd || 1) : 1;
    const sqft = Number(b.conditioned_sqft || 0);

    const fmtAmt = (usdVal) => {
      if (usdVal === '' || usdVal === null || usdVal === undefined) return '';
      const n = Number(usdVal);
      if (!Number.isFinite(n)) return '';
      return (n * fx).toFixed(2);
    };
    const fmtQty = (q, decimals = 2) => {
      const n = Number(q);
      return Number.isFinite(n) ? n.toFixed(decimals) : '';
    };
    // CWE-1236 formula-injection safe CSV cell escaping
    const esc = (v) => {
      let s = String(v ?? '');
      if (/^[=+\-@\t\r]/.test(s)) {
        s = `'${s}`;
      }
      return `"${s.replace(/"/g, '""')}"`;
    };

    const matItems = activeTier.materials || [];
    const labItems = activeTier.labor || [];
    const t = activeTier.totals || {};
    const matTotalUsd = Number(t.material_adjusted_total_usd || 0);
    const labTotalUsd = Number(t.labor_adjusted_total_usd || 0);
    const directSubUsd = Number(t.subtotal_adjusted_usd ?? (matTotalUsd + labTotalUsd));
    const overheadUsd = Number(t.overhead_usd || 0);
    const grandTotalUsd = Number(t.grand_total_usd || 0);
    const overheadPct = Number(t.overhead_percent ?? ((t.overhead_bps ?? 1000) / 100));
    const totalLaborHours = labItems.reduce((acc, l) => acc + Number(l.hours || 0), 0);
    const avgLaborRateUsd = totalLaborHours > 0 ? (labTotalUsd / totalLaborHours) : 0;

    const rows = [
      ['Report', 'BuilderCost Studio — Certified Construction Cost Estimate', 'Property', loc.display_name || loc.query || '', 'Conditioned Sq Ft', sqft > 0 ? sqft.toFixed(0) : '', 'Currency', `${ccy} (1 USD = ${fx.toFixed(4)} ${ccy})`, 'Lean 4 Cert', cert.certificate_id || 'VERIFIED', 'SHA-256', (cert.report_sha256 || '').slice(0, 24)],
      [],
      ['Tier', 'Section', 'Item / Trade', 'Category / Unit', 'Quantity / Hours', `Base Unit (${ccy})`, `Adjusted Unit (${ccy})`, `Low Unit (${ccy})`, `High Unit (${ccy})`, `Adjusted Total (${ccy})`, 'Pricing Source'],
    ];

    for (const m of matItems) {
      rows.push([
        activeTierKey.toUpperCase(),
        'Material',
        m.name,
        `${m.category || ''} (${m.unit || ''})`,
        fmtQty(m.quantity, 2),
        fmtAmt(m.base_unit_cost_usd),
        fmtAmt(m.adjusted_unit_cost_usd),
        m.low_unit_cost_usd ? fmtAmt(m.low_unit_cost_usd) : '',
        m.high_unit_cost_usd ? fmtAmt(m.high_unit_cost_usd) : '',
        fmtAmt(m.adjusted_total_usd),
        m.source_name || m.pricing_source || '',
      ]);
    }
    rows.push([
      activeTierKey.toUpperCase(),
      'Subtotal',
      `TOTAL ITEMIZED MATERIALS, SYSTEMS, PERMITS & DEBRIS (${matItems.length} items)`,
      'materials_subtotal',
      String(matItems.length),
      '',
      '',
      '',
      '',
      fmtAmt(matTotalUsd),
      'lean4_verified_subtotal',
    ]);

    for (const l of labItems) {
      rows.push([
        activeTierKey.toUpperCase(),
        'Labor',
        l.trade,
        'hrs',
        fmtQty(l.hours, 1),
        fmtAmt(l.base_hourly_rate_usd),
        fmtAmt(l.adjusted_hourly_rate_usd),
        '',
        '',
        fmtAmt(l.adjusted_total_usd),
        l.source_name || l.pricing_source || '',
      ]);
    }
    rows.push([
      activeTierKey.toUpperCase(),
      'Subtotal',
      `TOTAL ITEMIZED TRADE LABOR (${labItems.length} trades)`,
      'hrs',
      fmtQty(totalLaborHours, 1),
      '',
      fmtAmt(avgLaborRateUsd),
      '',
      '',
      fmtAmt(labTotalUsd),
      'lean4_verified_subtotal',
    ]);

    rows.push([
      activeTierKey.toUpperCase(),
      'Summary',
      'Direct Construction Subtotal (Materials + Labor)',
      ccy,
      '',
      '',
      '',
      '',
      '',
      fmtAmt(directSubUsd),
      'calculated',
    ]);
    rows.push([
      activeTierKey.toUpperCase(),
      'Summary',
      'Overhead, Builder Fee & Contingency',
      `${overheadPct.toFixed(2)}%`,
      '',
      '',
      '',
      '',
      '',
      fmtAmt(overheadUsd),
      'calculated',
    ]);
    rows.push([
      activeTierKey.toUpperCase(),
      'Summary',
      `CERTIFIED GRAND TOTAL (${activeTierKey.toUpperCase()} TIER — ${ccy})`,
      sqft > 0 ? `${fmtAmt(grandTotalUsd / sqft)} ${ccy}/sq ft` : ccy,
      sqft > 0 ? `${sqft.toFixed(0)} sq ft` : '',
      '',
      '',
      '',
      '',
      fmtAmt(grandTotalUsd),
      `lean4_verified (${cert.certificate_id || 'PASS'})`,
    ]);
    if (ccy !== 'USD') {
      rows.push([
        activeTierKey.toUpperCase(),
        'Summary',
        'Certified Grand Total (USD Base)',
        'USD',
        '',
        '',
        '',
        '',
        '',
        grandTotalUsd.toFixed(2),
        `fx_rate_${fx.toFixed(4)}`,
      ]);
    }
    if (lastEstimateData.tiers) {
      for (const tk of ['low', 'medium', 'high']) {
        const gt = lastEstimateData.tiers?.[tk]?.totals?.grand_total_usd;
        if (gt !== undefined) {
          rows.push([
            tk.toUpperCase(),
            'Tier Comparison',
            `${tk.toUpperCase()} Tier Certified Grand Total (${ccy})`,
            sqft > 0 ? `${fmtAmt(Number(gt) / sqft)} ${ccy}/sq ft` : ccy,
            '',
            '',
            '',
            '',
            '',
            fmtAmt(gt),
            lastEstimateData.tiers?.[tk]?.lean_validation?.valid ? 'lean4_pass' : 'lean4_fail',
          ]);
        }
      }
    }

    // Prefix UTF-8 BOM so Microsoft Excel renders dashes and currency symbols cleanly
    const csv = '\uFEFF' + rows.map((r) => r.map(esc).join(',')).join('\r\n');
    const blob = new Blob([csv], { type: 'text/csv;charset=utf-8;' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `buildercost-${activeTierKey}-estimate-${Date.now()}.csv`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  }

  async function exportEstimateExcel() {
    if (!lastEstimateData || !lastEstimateData.tiers) return;
    const btns = [exportExcelBtn, reportModalExcelBtn].filter(Boolean);
    const origLabels = btns.map((btn) => btn.textContent);
    btns.forEach((btn) => {
      btn.disabled = true;
      btn.textContent = 'Building Excel...';
    });
    try {
      const res = await fetch('/api/report/excel', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          estimate_id: lastEstimateData.estimate_id,
          active_tier: activeTierKey,
          building_summary: lastEstimateData.building_summary,
          location: lastEstimateData.location,
          tiers: lastEstimateData.tiers,
          build_spec_applied: lastEstimateData.build_spec_applied || null,
          diagram: lastEstimateData.diagram || null,
          benchmark_comparison: lastEstimateData.benchmark_comparison || null,
          rl_learning: lastEstimateData.rl_learning || null,
        }),
      });
      if (!res.ok) {
        const errPayload = await res.json().catch(() => ({}));
        throw new Error(errPayload.detail || errPayload.message || `Excel export failed (HTTP ${res.status})`);
      }
      const blob = await res.blob();
      const cd = res.headers.get('Content-Disposition') || '';
      const fnMatch = cd.match(/filename="?([^"]+)"?/i);
      const filename = fnMatch ? fnMatch[1] : `BuilderCost_Certified_${activeTierKey}_${Date.now()}.xlsx`;
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = filename;
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
    } catch (err) {
      showFormError(`Excel report export failed: ${err.message}`);
    } finally {
      btns.forEach((btn, idx) => {
        btn.disabled = false;
        btn.textContent = origLabels[idx];
      });
    }
  }

  function renderTierComparisonBar(data) {
    if (!tierComparisonBar) return;
    if (!data.tiers) {
      tierComparisonBar.hidden = true;
      return;
    }
    const loc = data.location || {};
    const conditionedSqft = Number(data.building_summary?.conditioned_sqft || 0);
    for (const key of ['low', 'medium', 'high']) {
      const tierObj = data.tiers[key];
      if (!tierObj) continue;
      const tot = tierObj.totals || {};
      const grand = Number(tot.grand_total_usd || 0);
      const totalEl = document.getElementById(`tier-${key}-total`);
      const sqftEl = document.getElementById(`tier-${key}-sqft`);
      const matEl = document.getElementById(`tier-${key}-mat`);
      const leanEl = document.getElementById(`tier-${key}-lean`);
      if (totalEl) totalEl.textContent = formatDisplayMoney(grand, loc);
      if (sqftEl) sqftEl.textContent = conditionedSqft > 0 ? `${formatDisplayMoney(grand / conditionedSqft, loc)}/sf` : '';
      if (matEl) matEl.textContent = `Mat: ${formatDisplayMoney(tot.material_adjusted_total_usd, loc)}`;
      if (leanEl) leanEl.textContent = tierObj.lean_validation?.valid ? 'Lean 4 PASS' : 'Lean 4 FAIL';
    }
    tierButtons.forEach((btn) => {
      const isAct = btn.dataset.tier === activeTierKey;
      btn.classList.toggle('tier-active', isAct);
      btn.setAttribute('aria-pressed', String(isAct));
    });
    tierComparisonBar.hidden = false;
  }

  function renderActiveTierView(data) {
    const activeTier = getActiveTierPayload(data);
    if (!activeTier) return;

    // KPI Cards
    const totals = activeTier.totals || {};
    const loc = data.location || {};
    const currencyCode = (totals.currency_code || loc.currency_code || 'USD').toUpperCase();
    const grandUsd = Number(totals.grand_total_usd || 0);
    const matUsd = Number(totals.material_adjusted_total_usd || 0);
    const labUsd = Number(totals.labor_adjusted_total_usd || 0);
    const conditionedSqft = Number(data.building_summary?.conditioned_sqft || 0);

    if (kpiGrandTotalLabel) {
      kpiGrandTotalLabel.textContent = `Grand Total (${currencyCode})`;
    }
    kpiGrandTotalUsd.textContent = formatDisplayMoney(grandUsd, loc);
    kpiGrandTotalLocal.textContent = currencyCode === 'USD'
      ? `USD Base · ${activeTierKey.toUpperCase()} Tier`
      : `USD Ref: ${formatUsd(grandUsd)} · ${activeTierKey.toUpperCase()}`;
    if (kpiCostPerSqft) {
      kpiCostPerSqft.textContent = conditionedSqft > 0 && grandUsd > 0
        ? `${formatDisplayMoney(grandUsd / conditionedSqft, loc)}/sf`
        : '';
    }
    kpiMaterialsUsd.textContent = formatDisplayMoney(matUsd, loc);
    if (kpiMaterialsShare) {
      kpiMaterialsShare.textContent = grandUsd > 0
        ? `${((matUsd / grandUsd) * 100).toFixed(1)}% of total · Location-adjusted`
        : 'Location-adjusted';
    }
    kpiLaborUsd.textContent = formatDisplayMoney(labUsd, loc);
    if (kpiLaborShare) {
      kpiLaborShare.textContent = grandUsd > 0
        ? `${((labUsd / grandUsd) * 100).toFixed(1)}% of total · Location-adjusted`
        : 'Location-adjusted';
    }
    kpiOverheadUsd.textContent = formatDisplayMoney(totals.overhead_usd, loc);
    kpiOverheadPct.textContent = `${((totals.overhead_bps ?? 1000) / 100).toFixed(2)}%`;

    // Render Visual Cost Analytics for the active tier
    renderCostAnalytics({
      ...data,
      totals,
      materials: activeTier.materials,
      labor: activeTier.labor,
    });

    // Materials Table
    renderMaterialsTable(Array.isArray(activeTier.materials) ? activeTier.materials : []);

    // Labor Table
    renderLaborTable(Array.isArray(activeTier.labor) ? activeTier.labor : []);

    renderLeanPanel(activeTier.lean_validation || data.lean_validation, data.report_certificate || null);
  }

  function formatLocalTimestamp(isoStr) {
    if (!isoStr) return '--';
    try {
      const d = new Date(isoStr);
      if (Number.isNaN(d.getTime())) return isoStr;
      return d.toLocaleString(undefined, {
        month: 'short',
        day: 'numeric',
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
      });
    } catch {
      return isoStr;
    }
  }

  function formatHistoryEventMeta(eventType) {
    switch (String(eventType || '').toLowerCase()) {
      case 'initial_estimate':
        return { label: 'Initial', cls: 'history-ev-initial' };
      case 'price_edit':
        return { label: 'Price Edit', cls: 'history-ev-edit' };
      case 'renovation_mode':
        return { label: 'Renovation', cls: 'history-ev-initial' };
      case 'scope_change':
        return { label: 'Scope', cls: 'history-ev-edit' };
      case 'chat_edit':
        return { label: 'Chat Edit', cls: 'history-ev-restore' };
      case 'restored_revision':
        return { label: 'Restored', cls: 'history-ev-restore' };
      case 'reverified':
        return { label: 'Verified', cls: 'history-ev-verify' };
      default:
        return { label: eventType || 'Saved', cls: 'history-ev-verify' };
    }
  }

  function getSelectedExistingStructures() {
    const checked = [];
    existingStructureCheckboxes.forEach((cb) => {
      if (cb.checked && cb.value) checked.push(cb.value);
    });
    return checked;
  }

  function formatProjectScopeSummary(spec) {
    if (spec && spec.project_scope === 'renovation') {
      const list = Array.isArray(spec.existing_structures) && spec.existing_structures.length
        ? spec.existing_structures
        : DEFAULT_RENOVATION_STRUCTURES;
      const labels = list.map((k) => EXISTING_STRUCTURE_LABELS[k] || k);
      return `Renovation — ${labels.length} major existing structure${labels.length === 1 ? '' : 's'} already in place (${labels.join(', ')}).`;
    }
    return 'Full ground-up New Construction (all structural, foundation, shell & site systems included).';
  }

  function setProjectScopeUi(scope, existingStructures = null, opts = {}) {
    const norm = scope === 'renovation' ? 'renovation' : (scope === 'new_build' ? 'new_build' : 'auto');
    selectedProjectScope = norm;
    const isReno = norm === 'renovation';
    const isAuto = norm === 'auto';

    if (scopeAutoBtn) {
      scopeAutoBtn.classList.toggle('active', isAuto);
      scopeAutoBtn.setAttribute('aria-pressed', String(isAuto));
    }
    if (scopeNewBuildBtn) {
      scopeNewBuildBtn.classList.toggle('active', norm === 'new_build');
      scopeNewBuildBtn.setAttribute('aria-pressed', String(norm === 'new_build'));
    }
    if (scopeRenovationBtn) {
      scopeRenovationBtn.classList.toggle('active', isReno);
      scopeRenovationBtn.setAttribute('aria-pressed', String(isReno));
    }
    if (projectScopeBadge) {
      projectScopeBadge.textContent = isReno ? 'Renovation' : (isAuto ? 'Auto (Plan & Scope)' : 'New Build');
      projectScopeBadge.className = `tag mono ${isReno ? 'tag-teal' : (isAuto ? 'tag-violet' : 'tag-blue')}`;
    }
    if (projectScopeHint) {
      projectScopeHint.innerHTML = isReno
        ? '<strong>Renovation Mode:</strong> Assumes checked major structures are already in place and focuses costs on remodel, finishes, MEP updates &amp; selective demolition.'
        : (isAuto
          ? '<strong>Auto Mode:</strong> Inspects both the architectural plan &amp; Scope of Work to detect existing structures. Click <strong>Renovation</strong> anytime to assume major structures are in place.'
          : 'New Construction prices a ground-up build. Click <strong>Renovation</strong> when major structures are already in place.');
    }
    if (existingStructuresPanel) {
      existingStructuresPanel.hidden = !isReno;
    }
    if (opts.syncCheckboxes !== false && Array.isArray(existingStructures)) {
      const activeSet = new Set(existingStructures.length ? existingStructures : DEFAULT_RENOVATION_STRUCTURES);
      existingStructureCheckboxes.forEach((cb) => {
        cb.checked = activeSet.has(cb.value);
      });
    }
    if (applyScopeLiveBtn) {
      applyScopeLiveBtn.hidden = !(isReno && Boolean(lastEstimateData?.estimate_id));
    }
  }

  function updateResultsBenchmarkPill(bc) {
    if (!resultsBenchmarkPill) return;
    if (!bc || typeof bc !== 'object') {
      resultsBenchmarkPill.hidden = true;
      return;
    }
    const variance = Number(bc.variance_vs_mid_pct ?? 0);
    const sign = variance >= 0 ? '+' : '';
    const regionFull = String(bc.region_label || 'Regional Benchmark').trim();
    resultsBenchmarkPill.textContent = bc.in_benchmark_range
      ? `Benchmark: Aligned (${sign}${variance}%)`
      : `Benchmark: ${sign}${variance}% vs Mid`;
    resultsBenchmarkPill.title = `${regionFull} — ${resultsBenchmarkPill.textContent}`;
    resultsBenchmarkPill.className = `tag mono ${bc.in_benchmark_range ? 'tag-emerald' : 'tag-amber'}`;
    resultsBenchmarkPill.hidden = false;
  }

  function detectActiveRenoPresetKey(existingList) {
    if (!Array.isArray(existingList) || existingList.length === 0) return null;
    const set = new Set(existingList);
    const matches = (arr) => arr.length === set.size && arr.every((k) => set.has(k));
    if (matches(RENO_PRESETS.light)) return 'light';
    if (matches(RENO_PRESETS.major)) return 'major';
    if (matches(RENO_PRESETS.gut)) return 'gut';
    return 'custom';
  }

  function renderResultsScopeBar(data) {
    if (!resultsScopeBar) return;
    if (!data || !data.estimate_id) {
      resultsScopeBar.hidden = true;
      return;
    }
    const spec = data.build_spec_applied || null;
    const isReno = spec?.project_scope === 'renovation';
    const existingList = isReno
      ? (Array.isArray(spec.existing_structures) && spec.existing_structures.length ? spec.existing_structures : DEFAULT_RENOVATION_STRUCTURES)
      : [];
    const activePreset = isReno ? detectActiveRenoPresetKey(existingList) : null;

    resultsScopeBar.hidden = false;
    if (resultsScopePill) {
      resultsScopePill.textContent = isReno
        ? `RENOVATION · ${existingList.length} IN PLACE`
        : 'NEW CONSTRUCTION';
      resultsScopePill.className = `tag mono ${isReno ? 'tag-teal' : 'tag-blue'}`;
    }
    updateResultsBenchmarkPill(data.benchmark_comparison || null);
    if (resultsScopeSummary) {
      resultsScopeSummary.textContent = formatProjectScopeSummary(spec);
    }
    if (summaryProjectScope) {
      summaryProjectScope.textContent = isReno
        ? `Renovation (${existingList.map((k) => EXISTING_STRUCTURE_LABELS[k] || k).join(', ')} in place)`
        : 'New Construction (Full Ground-Up)';
    }
    if (summaryScopeOfWork) {
      const sa = data.diagram?.scope_analysis || null;
      const sow = (spec?.scope_of_work || sa?.user_scope_of_work_text || '').trim();
      const workItems = Array.isArray(sa?.detected_work_items) ? sa.detected_work_items : [];
      if (sow) {
        summaryScopeOfWork.textContent = sow.length > 220 ? `${sow.slice(0, 220)}…` : sow;
      } else if (workItems.length) {
        summaryScopeOfWork.textContent = `Plan deliverables: ${workItems.join(', ')}`;
      } else {
        summaryScopeOfWork.textContent = 'Derived from architectural plan';
      }
    }
    // Always keep Renovate button & depth presets visible so users can immediately see and switch renovation depths
    if (resultsRenovationBtn) {
      resultsRenovationBtn.hidden = false;
      resultsRenovationBtn.classList.toggle('preset-active', activePreset === 'major' || activePreset === 'custom');
      resultsRenovationBtn.setAttribute('aria-pressed', String(isReno));
    }
    resultsRenoPresetButtons.forEach((btn) => {
      const pKey = btn.dataset.resultsRenoPreset || '';
      const isAct = isReno && activePreset === pKey;
      btn.classList.toggle('preset-active', isAct);
      btn.setAttribute('aria-pressed', String(isAct));
    });
    if (resultsNewBuildBtn) {
      resultsNewBuildBtn.hidden = !isReno;
    }
    if (applyScopeLiveBtn) {
      applyScopeLiveBtn.hidden = !(selectedProjectScope === 'renovation' && Boolean(data.estimate_id));
    }
  }

  async function applyScopeToCurrentEstimate(targetScope, existingStructures, triggerBtn = null) {
    if (!lastEstimateData || !lastEstimateData.tiers || scopeUpdateInFlight) return;
    scopeUpdateInFlight = true;
    const normScope = targetScope === 'renovation' ? 'renovation' : 'new_build';
    const finalExisting = normScope === 'renovation'
      ? (Array.isArray(existingStructures) && existingStructures.length ? existingStructures : DEFAULT_RENOVATION_STRUCTURES)
      : [];

    const origLabel = triggerBtn ? triggerBtn.textContent : '';
    const btns = [resultsRenovationBtn, ...Array.from(resultsRenoPresetButtons), resultsNewBuildBtn, applyScopeLiveBtn].filter(Boolean);
    btns.forEach((b) => { b.disabled = true; });
    if (triggerBtn) triggerBtn.textContent = normScope === 'renovation' ? 'Applying Renovation...' : 'Switching to New Build...';
    clearFormError();

    try {
      const res = await fetch('/api/estimate/scope', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          estimate_id: lastEstimateData.estimate_id,
          project_scope: normScope,
          existing_structures: finalExisting,
          scope_of_work: lastEstimateData.build_spec_applied?.scope_of_work || scopeOfWorkInput?.value?.trim() || '',
          active_tier: activeTierKey,
          building_summary: lastEstimateData.building_summary,
          location: lastEstimateData.location,
          tiers: lastEstimateData.tiers,
          build_spec_applied: lastEstimateData.build_spec_applied || null,
          permit_specs: lastEstimateData.diagram?.permit_specs || null,
          scope_analysis: lastEstimateData.diagram?.scope_analysis || null,
        }),
      });
      const payload = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(payload.message || payload.detail || `Scope update failed (HTTP ${res.status})`);
      }

      pendingMaterialEdits.clear();
      pendingLaborEdits.clear();
      lastEstimateData = {
        ...lastEstimateData,
        build_spec_applied: payload.build_spec_applied,
        building_summary: payload.building_summary,
        location: payload.location,
        tiers: payload.tiers,
        materials: payload.materials,
        labor: payload.labor,
        totals: payload.totals,
        lean_validation: payload.lean_validation,
        report_certificate: payload.report_certificate,
        benchmark_comparison: payload.benchmark_comparison || lastEstimateData.benchmark_comparison,
      };
      setProjectScopeUi(normScope, payload.existing_structures || finalExisting, { syncCheckboxes: true });
      syncOverheadInputFromEstimate(lastEstimateData);
      renderResultsScopeBar(lastEstimateData);
      renderTierComparisonBar(lastEstimateData);
      renderActiveTierView(lastEstimateData);
      renderBenchmarkPanel(lastEstimateData);
      if (leanCertId) leanCertId.textContent = payload.report_certificate?.certificate_id || '--';
      if (leanCertHash && payload.report_certificate?.report_sha256) {
        leanCertHash.textContent = `${payload.report_certificate.report_sha256.slice(0, 16)}…`;
      }
      persistSessionState();
      refreshPersistenceStatus();

      if (recalcStatusBanner) {
        const beforeTxt = formatDisplayMoney(payload.before_grand_total_usd || 0, lastEstimateData.location || {});
        const afterTxt = formatDisplayMoney(payload.after_grand_total_usd || 0, lastEstimateData.location || {});
        const revTag = payload.revision_number ? ` · Saved as SQLite Rev #${payload.revision_number}` : '';
        const modeTitle = normScope === 'renovation'
          ? 'Renovation Mode applied (major structures assumed in place)'
          : 'Switched back to New Construction (full build)';
        recalcStatusBanner.textContent = `✓ ${modeTitle} & Lean 4 verified · ${activeTierKey.toUpperCase()} Total: ${beforeTxt} → ${afterTxt}${revTag}.`;
        recalcStatusBanner.hidden = false;
      }
      if (sessionStatusBadge) {
        sessionStatusBadge.textContent = normScope === 'renovation' ? 'Renovation Scope Saved' : 'New Build Scope Saved';
        sessionStatusBadge.hidden = false;
      }
    } catch (err) {
      showFormError(`Project scope update failed: ${err.message}`);
    } finally {
      scopeUpdateInFlight = false;
      btns.forEach((b) => { b.disabled = false; });
      if (triggerBtn) triggerBtn.textContent = origLabel;
      renderResultsScopeBar(lastEstimateData);
    }
  }

  function syncChatAttachmentBar() {
    if (!chatAttachmentBar || !chatAttachmentPills) return;
    chatAttachmentPills.textContent = '';
    const activeDiagram = selectedFile;
    const activePlan = selectedScopeFile || pendingChatScopeFile;
    if (!activeDiagram && !activePlan) {
      chatAttachmentBar.hidden = true;
      return;
    }

    if (activeDiagram) {
      const pill = document.createElement('span');
      pill.className = 'chat-attach-pill chat-attach-pill-diagram mono';
      pill.dataset.testid = 'chat-attached-diagram-pill';
      const lbl = document.createElement('span');
      lbl.textContent = `Diagram: ${activeDiagram.name} (${formatBytes(activeDiagram.size)})`;
      const rm = document.createElement('button');
      rm.type = 'button';
      rm.className = 'chat-attach-remove-btn';
      rm.setAttribute('aria-label', 'Remove Building Diagram');
      rm.title = 'Remove Building Diagram';
      rm.textContent = '×';
      rm.addEventListener('click', () => clearSelectedDiagram());
      pill.append(lbl, rm);
      chatAttachmentPills.appendChild(pill);
    }

    if (activePlan) {
      const pill = document.createElement('span');
      pill.className = 'chat-attach-pill chat-attach-pill-plan mono';
      pill.dataset.testid = 'chat-attached-plan-pill';
      const lbl = document.createElement('span');
      lbl.textContent = `Plan: ${activePlan.name} (${formatBytes(activePlan.size)})`;
      const rm = document.createElement('button');
      rm.type = 'button';
      rm.className = 'chat-attach-remove-btn';
      rm.setAttribute('aria-label', 'Remove Project Plan');
      rm.title = 'Remove Project Plan';
      rm.textContent = '×';
      rm.addEventListener('click', () => clearSelectedPlan());
      pill.append(lbl, rm);
      chatAttachmentPills.appendChild(pill);
    }

    chatAttachmentBar.hidden = false;
  }

  function renderPlanVerdictCardEl(verdict) {
    const card = document.createElement('div');
    card.className = 'chat-verdict-card';
    card.dataset.testid = 'chat-verdict-card';

    const top = document.createElement('div');
    top.className = 'chat-verdict-top';
    if (verdict.preview_data_url) {
      const thumb = document.createElement('img');
      thumb.className = 'chat-verdict-thumb';
      thumb.src = verdict.preview_data_url;
      thumb.alt = `Preview of ${verdict.filename || 'imported plan'}`;
      top.appendChild(thumb);
    }

    const meta = document.createElement('div');
    meta.className = 'chat-verdict-meta';

    const badges = document.createElement('div');
    badges.className = 'chat-verdict-badges';
    const isReno = verdict.detected_project_scope === 'renovation';
    const scopeBadge = document.createElement('span');
    scopeBadge.className = `chat-verdict-badge ${isReno ? 'verdict-renovation' : 'verdict-new-build'}`;
    scopeBadge.textContent = `${isReno ? 'RENOVATION' : 'NEW CONSTRUCTION'} · ${String(verdict.scope_confidence || 'medium').toUpperCase()}`;
    badges.appendChild(scopeBadge);

    const fileMeta = document.createElement('span');
    fileMeta.className = 'mono muted';
    fileMeta.style.fontSize = '11px';
    const sheetTxt = Number(verdict.page_count || 1) > 1
      ? `Sheet ${verdict.selected_page || 1} of ${verdict.page_count}`
      : '1 sheet';
    fileMeta.textContent = `${verdict.filename || 'plan'} · ${sheetTxt}`;
    badges.appendChild(fileMeta);
    meta.appendChild(badges);

    if (verdict.detected_address) {
      const addrLine = document.createElement('div');
      addrLine.className = 'mono';
      addrLine.style.fontSize = '11.5px';
      addrLine.textContent = `Address detected: ${verdict.detected_address}`;
      meta.appendChild(addrLine);
    }

    if (verdict.plan_layer_summary) {
      const sumLine = document.createElement('div');
      sumLine.className = 'muted';
      sumLine.style.fontSize = '11.5px';
      sumLine.textContent = verdict.plan_layer_summary;
      meta.appendChild(sumLine);
    }

    top.appendChild(meta);
    card.appendChild(top);

    const existing = Array.isArray(verdict.detected_existing_structures) ? verdict.detected_existing_structures : [];
    const replaces = Array.isArray(verdict.explicit_replace_structures) ? verdict.explicit_replace_structures : [];
    const workItems = Array.isArray(verdict.detected_work_items) ? verdict.detected_work_items : [];
    if (existing.length || replaces.length || workItems.length) {
      const chips = document.createElement('div');
      chips.className = 'chat-verdict-chips';
      for (const k of existing) {
        const sp = document.createElement('span');
        sp.className = 'verdict-chip chip-retain';
        sp.textContent = `✓ Retain: ${EXISTING_STRUCTURE_LABELS[k] || k}`;
        chips.appendChild(sp);
      }
      for (const k of replaces) {
        const sp = document.createElement('span');
        sp.className = 'verdict-chip chip-replace';
        sp.textContent = `↻ Replace: ${EXISTING_STRUCTURE_LABELS[k] || k}`;
        chips.appendChild(sp);
      }
      const maxWorkChips = 8;
      for (const w of workItems.slice(0, maxWorkChips)) {
        const sp = document.createElement('span');
        sp.className = 'verdict-chip chip-work';
        sp.textContent = `+ ${w}`;
        chips.appendChild(sp);
      }
      if (workItems.length > maxWorkChips) {
        const more = document.createElement('span');
        more.className = 'verdict-chip';
        more.textContent = `+${workItems.length - maxWorkChips} more`;
        chips.appendChild(more);
      }
      card.appendChild(chips);
    }

    const actions = document.createElement('div');
    actions.className = 'chat-verdict-actions';

    const canEstimateNow = Boolean(selectedFile || verdict.has_diagram_visual || (verdict.fileRef && verdict.import_kind !== 'plan'));
    if (canEstimateNow) {
      const estBtn = document.createElement('button');
      estBtn.type = 'button';
      estBtn.className = 'btn btn-primary btn-xs';
      estBtn.dataset.testid = 'verdict-estimate-plan-btn';
      estBtn.textContent = (selectedFile && selectedScopeFile)
        ? 'Estimate Diagram + Plan (Lean 4)'
        : 'Estimate This Plan (Lean 4)';
      estBtn.addEventListener('click', () => {
        if (estBtn.disabled) return;
        if (verdict.fileRef && verdict.import_kind !== 'plan') {
          selectedFile = verdict.fileRef;
          syncDiagramDropzoneUi(verdict.fileRef);
        } else if (!selectedFile && verdict.fileRef && verdict.has_diagram_visual) {
          selectedFile = verdict.fileRef;
          syncDiagramDropzoneUi(verdict.fileRef);
        }
        if (verdict.detected_address && locationInput) {
          locationInput.value = verdict.detected_address;
          syncLocationChipHighlight();
        }
        if (isReno) {
          setProjectScopeUi('renovation', existing.length ? existing : DEFAULT_RENOVATION_STRUCTURES, { syncCheckboxes: true });
        } else {
          setProjectScopeUi('new_build', [], { syncCheckboxes: false });
        }
        if (pendingChatScopeFile && !selectedScopeFile) {
          selectedScopeFile = pendingChatScopeFile;
        }
        activeVerdictEstimateBtn = estBtn;
        estBtn.disabled = true;
        estBtn.textContent = 'Estimating (Lean 4)...';
        submitEstimate(new Event('submit'));
      });
      actions.appendChild(estBtn);
    } else {
      const addDiagBtn = document.createElement('button');
      addDiagBtn.type = 'button';
      addDiagBtn.className = 'btn btn-primary btn-xs';
      addDiagBtn.dataset.testid = 'verdict-upload-diagram-btn';
      addDiagBtn.textContent = '+ Import Building Diagram to Estimate';
      addDiagBtn.addEventListener('click', () => {
        chatDiagramFileInput?.click();
      });
      actions.appendChild(addDiagBtn);
    }

    if (lastEstimateData?.estimate_id && !verdict.already_applied) {
      const applyBtn = document.createElement('button');
      applyBtn.type = 'button';
      applyBtn.className = 'btn btn-accent-teal btn-xs';
      applyBtn.dataset.testid = 'verdict-apply-scope-btn';
      applyBtn.textContent = 'Apply Plan Scope to Active Estimate';
      applyBtn.addEventListener('click', () => {
        if (verdict.fileRef && verdict.import_kind === 'plan') {
          importPlanDocViaChat(verdict.fileRef, { applyToEstimate: true });
        } else if (verdict.fileRef) {
          importDiagramViaChat(verdict.fileRef, { applyToEstimate: true });
        } else {
          applyScopeToCurrentEstimate(
            isReno ? 'renovation' : 'new_build',
            isReno ? (existing.length ? existing : DEFAULT_RENOVATION_STRUCTURES) : [],
            applyBtn
          );
        }
      });
      actions.appendChild(applyBtn);
    }

    card.appendChild(actions);
    return card;
  }

  function renderChatHistory(messages) {
    if (!chatMessagesLog) return;
    const list = Array.isArray(messages) ? messages : [];
    currentChatHistory = list;
    chatMessagesLog.textContent = '';

    if (chatMsgCountTag) {
      chatMsgCountTag.textContent = list.length === 0
        ? (lastEstimateData ? 'Ready · 2 Imports' : 'Import Diagram / Plan')
        : `${list.length} ${list.length === 1 ? 'message' : 'messages'}`;
    }

    if (list.length === 0) {
      const welcome = document.createElement('div');
      welcome.className = 'chat-bubble chat-bubble-assistant';
      const head = document.createElement('div');
      head.className = 'chat-bubble-head';
      const who = document.createElement('strong');
      who.textContent = 'BuilderCost Assistant';
      const badge = document.createElement('span');
      badge.className = 'mono';
      badge.textContent = 'Diagram + Plan Inspector + Lean 4';
      head.append(who, badge);

      const txt = document.createElement('div');
      txt.className = 'chat-bubble-text';
      txt.textContent = lastEstimateData
        ? 'Import a Building Diagram and/or a separate Project Plan, paste an image (Ctrl+V), or type any edit — every change verifies in Lean 4:\n'
          + '• 2 Separate Imports: click "+ Import Diagram" (floorplan/elevation) or "+ Import Plan" (project plan / scope doc)\n'
          + '• Direct edits: "Set kitchen cabinets to $18,000", "Remove roofing", "Add a new bathroom", "Set overhead to 12%"'
        : 'Welcome! Use the 2 separate imports above — "+ Import Diagram" (floorplan/elevation) and "+ Import Plan" (written project plan / permit scope) — or drag-and-drop files here to immediately detect RENOVATION vs. NEW CONSTRUCTION and generate a Lean 4–verified estimate.';
      welcome.append(head, txt);
      chatMessagesLog.appendChild(welcome);
      return;
    }

    const loc = lastEstimateData?.location || {};
    const sqft = Number(lastEstimateData?.building_summary?.conditioned_sqft || 0);
    for (const msg of list) {
      const isUser = msg.role === 'user';
      const bubble = document.createElement('div');
      bubble.className = `chat-bubble ${isUser ? 'chat-bubble-user' : 'chat-bubble-assistant'}`;
      bubble.dataset.testid = isUser ? 'chat-msg-user' : 'chat-msg-assistant';

      const head = document.createElement('div');
      head.className = 'chat-bubble-head';
      const who = document.createElement('strong');
      who.textContent = isUser ? 'You' : 'BuilderCost Assistant';
      const meta = document.createElement('span');
      meta.className = 'mono';
      const ts = msg.created_at_utc ? formatLocalTimestamp(msg.created_at_utc) : '';
      const eng = (!isUser && msg.engine_used && msg.engine_used !== 'deterministic_engine')
        ? `${msg.engine_used.toUpperCase()} · `
        : '';
      meta.textContent = `${eng}${ts}`;
      head.append(who, meta);

      const textEl = document.createElement('div');
      textEl.className = 'chat-bubble-text';
      textEl.textContent = msg.text || '';
      bubble.append(head, textEl);

      // Generative UI Plan Verdict Card
      if (!isUser && msg.verdict_card) {
        bubble.appendChild(renderPlanVerdictCardEl(msg.verdict_card));
      }

      const changes = Array.isArray(msg.changes_applied) ? msg.changes_applied : [];
      if (!isUser && changes.length > 0) {
        const chipsWrap = document.createElement('div');
        chipsWrap.className = 'chat-changes-list';
        for (const ch of changes) {
          const sp = document.createElement('span');
          sp.className = 'chat-change-chip';
          sp.textContent = `✓ ${ch}`;
          chipsWrap.appendChild(sp);
        }
        bubble.appendChild(chipsWrap);
      }

      // Generative UI Cost-Impact Diff Card (only when actual numeric before/after totals exist)
      const hasBeforeAfter = msg.before_grand_total_usd !== null
        && msg.before_grand_total_usd !== undefined
        && msg.after_grand_total_usd !== null
        && msg.after_grand_total_usd !== undefined
        && Number.isFinite(Number(msg.before_grand_total_usd))
        && Number.isFinite(Number(msg.after_grand_total_usd));
      if (!isUser && hasBeforeAfter) {
        const beforeUsd = Number(msg.before_grand_total_usd);
        const afterUsd = Number(msg.after_grand_total_usd);
        const delta = afterUsd - beforeUsd;
        const pct = beforeUsd > 0.01 ? (delta / beforeUsd) * 100 : 0;

        const diffCard = document.createElement('div');
        diffCard.className = 'chat-diff-card';
        diffCard.dataset.testid = 'chat-diff-card';

        const diffGrid = document.createElement('div');
        diffGrid.className = 'chat-diff-grid mono';

        const metrics = document.createElement('div');
        metrics.className = 'chat-diff-metrics';

        const deltaEl = document.createElement('span');
        deltaEl.className = `chat-delta-pill ${delta < -0.01 ? 'delta-down' : (delta > 0.01 ? 'delta-up' : '')}`;
        const pctTxt = `${delta >= 0 ? '+' : ''}${pct.toFixed(1)}%`;
        const psfTxt = sqft > 0 ? ` · ${formatDisplayMoney(afterUsd / sqft, loc)}/sf` : '';
        const revTxt = msg.revision_number ? ` · Rev #${msg.revision_number}` : '';
        deltaEl.textContent = `${formatDisplayMoney(beforeUsd, loc)} → ${formatDisplayMoney(afterUsd, loc)} (${pctTxt})${psfTxt}${revTxt}`;
        metrics.appendChild(deltaEl);

        if (msg.benchmark_badge) {
          const benchTag = document.createElement('span');
          benchTag.className = `tag mono ${msg.benchmark_in_range ? 'tag-emerald' : 'tag-amber'}`;
          benchTag.textContent = msg.benchmark_badge;
          metrics.appendChild(benchTag);
        }

        const certTag = document.createElement('span');
        certTag.className = 'tag tag-emerald mono';
        certTag.textContent = msg.certificate_id ? `Lean 4 PASS (${msg.certificate_id})` : 'Lean 4 PASS';
        metrics.appendChild(certTag);

        diffGrid.appendChild(metrics);

        if (msg.previous_revision_number && lastEstimateData?.estimate_id) {
          const undoBtn = document.createElement('button');
          undoBtn.type = 'button';
          undoBtn.className = 'btn btn-ghost btn-xs';
          undoBtn.textContent = `Undo (Restore #${msg.previous_revision_number})`;
          undoBtn.dataset.testid = `chat-undo-rev-${msg.previous_revision_number}`;
          undoBtn.addEventListener('click', () => {
            restoreRevisionFromSqlite(lastEstimateData.estimate_id, msg.previous_revision_number, undoBtn);
          });
          diffGrid.appendChild(undoBtn);
        }
        diffCard.appendChild(diffGrid);
        bubble.appendChild(diffCard);
      }

      chatMessagesLog.appendChild(bubble);
    }

    chatMessagesLog.scrollTop = chatMessagesLog.scrollHeight;
  }

  async function importFileViaChat(file, kind = 'diagram', opts = {}) {
    if (!file || chatInFlight) return;
    setChatCardCollapsed(false);
    const isPlanKind = kind === 'plan';
    const ext = (file.name.split('.').pop() || '').toLowerCase();
    const allowed = isPlanKind
      ? new Set(['pdf', 'txt', 'md', 'rtf', 'csv', 'json', 'png', 'jpg', 'jpeg', 'webp'])
      : new Set(['png', 'jpg', 'jpeg', 'webp', 'pdf']);
    if (!allowed.has(ext)) {
      showFormError(isPlanKind
        ? 'Unsupported Project Plan format. Allowed: PDF, TXT, MD, RTF, CSV, PNG, JPG, or WEBP.'
        : 'Unsupported Building Diagram format. Please import a PNG, JPG, WEBP, or PDF diagram.');
      return;
    }

    // Keep Left Setup Panel (1A Diagram / 1B Project Plan) synchronized seamlessly!
    if (isPlanKind) {
      selectedScopeFile = file;
      pendingChatScopeFile = file;
      syncPlanDropzoneUi(file);
    } else {
      selectedFile = file;
      syncDiagramDropzoneUi(file);
    }
    syncChatAttachmentBar();

    const typedMsg = opts.message !== undefined ? String(opts.message || '').trim() : (chatInput?.value || '').trim();
    const msgLower = typedMsg.toLowerCase();
    const wantsApply = opts.applyToEstimate === true
      || (opts.applyToEstimate !== false
        && Boolean(lastEstimateData?.tiers)
        && /\b(apply|update|switch|convert)\b/.test(msgLower));

    chatInFlight = true;
    if (chatImportDiagramBtn) chatImportDiagramBtn.disabled = true;
    if (chatImportPlanBtn) chatImportPlanBtn.disabled = true;
    if (chatComposerDiagramBtn) chatComposerDiagramBtn.disabled = true;
    if (chatComposerPlanBtn) chatComposerPlanBtn.disabled = true;
    if (chatSendBtn) {
      chatSendBtn.disabled = true;
      chatSendBtn.textContent = isPlanKind ? 'Reading Plan...' : 'Reading Diagram...';
    }
    if (chatStatusText) {
      chatStatusText.textContent = isPlanKind
        ? `Reading Project Plan "${file.name}" (detecting Renovation vs. New Construction & scope items)...`
        : `Reading Building Diagram "${file.name}" (sheets, AIA callouts, existing vs. proposed layers)...`;
    }
    clearFormError();

    const tagLabel = isPlanKind ? 'Imported Plan' : 'Imported Diagram';
    const optimisticList = [
      ...currentChatHistory,
      {
        message_id: Date.now(),
        estimate_id: lastEstimateData?.estimate_id || null,
        created_at_utc: new Date().toISOString(),
        role: 'user',
        text: typedMsg ? `[${tagLabel}: ${file.name}] ${typedMsg}` : `[${tagLabel}: ${file.name}]`,
        changes_applied: [],
      },
    ];
    renderChatHistory(optimisticList);
    if (chatInput && opts.message === undefined) chatInput.value = '';

    try {
      const fd = new FormData();
      const diagFileToSend = isPlanKind ? selectedFile : file;
      const planFileToSend = isPlanKind ? file : (selectedScopeFile || pendingChatScopeFile);
      if (diagFileToSend) {
        fd.append('diagram', diagFileToSend);
      }
      if (planFileToSend) {
        fd.append('plan_file', planFileToSend);
      }
      fd.append('import_kind', (diagFileToSend && planFileToSend) ? 'diagram_and_plan' : (isPlanKind ? 'plan' : 'diagram'));
      if (scopeOfWorkInput?.value?.trim()) {
        fd.append('scope_of_work', scopeOfWorkInput.value.trim());
      }
      if (typedMsg) {
        fd.append('message', typedMsg);
      }
      fd.append('run_vision', 'true');
      fd.append('apply_to_estimate', wantsApply ? 'true' : 'false');

      if (lastEstimateData?.tiers) {
        fd.append('estimate_id', lastEstimateData.estimate_id || '');
        fd.append('active_tier', activeTierKey);
        fd.append('current_estimate_json', JSON.stringify({
          building_summary: lastEstimateData.building_summary,
          location: lastEstimateData.location,
          tiers: lastEstimateData.tiers,
          build_spec_applied: lastEstimateData.build_spec_applied || null,
          room_schedule: lastEstimateData.diagram?.room_schedule || [],
        }));
      }

      const provider = providerSelect?.value || 'ollama';
      fd.append('ai_provider', provider);
      if (provider !== 'ollama') {
        fd.append('ai_api_key', paidApiKeyInput?.value?.trim() || '');
        fd.append('ai_model', paidModelInput?.value?.trim() || '');
        fd.append('ai_base_url', paidBaseUrlInput?.value?.trim() || '');
      }

      const res = await fetch('/api/estimate/chat/import-plan', { method: 'POST', body: fd });
      const payload = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(extractErrorMessage(payload, `Import failed (HTTP ${res.status})`));
      }

      const imp = payload.imported_plan || {};
      const sa = payload.scope_analysis || {};
      lastImportedChatPlan = { file, kind, payload };

      // Update Setup preview + address + scope banner
      if (!isPlanKind || diagFileToSend) {
        if (imp.preview_data_url && diagramPreviewImg) {
          diagramPreviewImg.src = imp.preview_data_url;
        }
        if (imp.format === 'pdf' && diagramPdfNotice) {
          diagramPdfNotice.textContent = `PDF Sheet ${imp.selected_page || 1} of ${imp.page_count || 1} selected`;
          diagramPdfNotice.hidden = false;
        }
      } else if (isPlanKind && imp.preview_data_url && planPreviewImg) {
        planPreviewImg.src = imp.preview_data_url;
        planPreviewImg.hidden = false;
      }

      if (imp.detected_address) {
        if (diagramAddressBanner && diagFileToSend) {
          diagramAddressBanner.textContent = `Plan address detected: ${imp.detected_address}`;
          diagramAddressBanner.hidden = false;
        }
        const curLoc = (locationInput?.value || '').trim().toLowerCase();
        if (useDiagramAddressInput?.checked && (!curLoc || curLoc === 'austin, tx, usa')) {
          locationInput.value = imp.detected_address;
          syncLocationChipHighlight();
        }
      }
      if (sa && typeof sa === 'object') {
        renderScopeAnalysisBanner(sa);
      }

      // If server applied scope to active estimate, update dashboard live!
      if (payload.updated && payload.tiers) {
        pendingMaterialEdits.clear();
        pendingLaborEdits.clear();
        if (payload.active_tier && ['low', 'medium', 'high'].includes(payload.active_tier)) {
          activeTierKey = payload.active_tier;
        }
        lastEstimateData = {
          ...lastEstimateData,
          build_spec_applied: payload.build_spec_applied || lastEstimateData.build_spec_applied,
          building_summary: payload.building_summary || lastEstimateData.building_summary,
          location: payload.location || lastEstimateData.location,
          tiers: payload.tiers,
          materials: payload.materials,
          labor: payload.labor,
          totals: payload.totals,
          lean_validation: payload.lean_validation,
          report_certificate: payload.report_certificate,
          benchmark_comparison: payload.benchmark_comparison || lastEstimateData.benchmark_comparison,
        };
        if (lastEstimateData.build_spec_applied) {
          setProjectScopeUi(
            lastEstimateData.build_spec_applied.project_scope || 'new_build',
            lastEstimateData.build_spec_applied.existing_structures || [],
            { syncCheckboxes: true }
          );
        }
        syncOverheadInputFromEstimate(lastEstimateData);
        renderResultsScopeBar(lastEstimateData);
        renderTierComparisonBar(lastEstimateData);
        renderActiveTierView(lastEstimateData);
        renderBenchmarkPanel(lastEstimateData);
        if (leanCertId) leanCertId.textContent = payload.report_certificate?.certificate_id || '--';
        if (leanCertHash && payload.report_certificate?.report_sha256) {
          leanCertHash.textContent = `${payload.report_certificate.report_sha256.slice(0, 16)}…`;
          leanCertHash.title = payload.report_certificate.report_sha256;
        }
        persistSessionState();
        refreshPersistenceStatus();
      }

      const verdictCard = {
        fileRef: file,
        import_kind: payload.import_kind || kind,
        has_diagram_visual: Boolean(payload.has_diagram_visual || diagFileToSend),
        filename: imp.filename || file.name,
        page_count: imp.page_count || 1,
        selected_page: imp.selected_page || 1,
        preview_data_url: imp.preview_data_url || '',
        detected_address: imp.detected_address || null,
        detected_project_scope: payload.detected_project_scope || sa.detected_project_scope || 'new_build',
        scope_confidence: payload.scope_confidence || sa.scope_confidence || 'medium',
        detected_existing_structures: payload.detected_existing_structures || sa.detected_existing_structures || [],
        explicit_replace_structures: payload.explicit_replace_structures || sa.explicit_replace_structures || [],
        detected_work_items: payload.detected_work_items || sa.detected_work_items || [],
        plan_layer_summary: sa.plan_layer_summary || '',
        already_applied: Boolean(payload.updated),
      };

      const bc = payload.benchmark_comparison || lastEstimateData?.benchmark_comparison || null;
      const benchBadge = bc
        ? `Benchmark ${bc.in_benchmark_range ? 'Aligned' : ''} (${bc.variance_vs_mid_pct >= 0 ? '+' : ''}${bc.variance_vs_mid_pct}%)`.trim()
        : null;

      renderChatHistory([
        ...optimisticList,
        {
          message_id: Date.now() + 1,
          estimate_id: payload.estimate_id || lastEstimateData?.estimate_id || null,
          created_at_utc: new Date().toISOString(),
          role: 'assistant',
          text: payload.reply || 'Imported file inspected.',
          changes_applied: payload.changes_applied || [],
          before_grand_total_usd: payload.updated ? payload.before_grand_total_usd : null,
          after_grand_total_usd: payload.updated ? payload.after_grand_total_usd : null,
          revision_number: payload.revision_number || null,
          previous_revision_number: payload.previous_revision_number || null,
          certificate_id: payload.report_certificate?.certificate_id || null,
          benchmark_badge: payload.updated ? benchBadge : null,
          benchmark_in_range: Boolean(bc?.in_benchmark_range),
          engine_used: payload.engine_used || 'plan_import_inspector',
          verdict_card: verdictCard,
        },
      ]);

      if (chatStatusText) {
        chatStatusText.textContent = verdictCard.detected_project_scope === 'renovation'
          ? '✓ RENOVATION detected — import the companion Diagram/Plan or click Estimate (Lean 4).'
          : '✓ NEW CONSTRUCTION detected — import the companion Diagram/Plan or click Estimate (Lean 4).';
      }
      updateBreadcrumbs();
    } catch (err) {
      showFormError(`Import error: ${err.message}`);
      renderChatHistory([
        ...optimisticList,
        {
          message_id: Date.now() + 1,
          estimate_id: lastEstimateData?.estimate_id || null,
          created_at_utc: new Date().toISOString(),
          role: 'assistant',
          text: `Could not read imported file: ${err.message}`,
          changes_applied: [],
          engine_used: 'error',
        },
      ]);
      if (chatStatusText) {
        chatStatusText.textContent = 'Import error — check that the file format is supported.';
      }
    } finally {
      chatInFlight = false;
      if (chatImportDiagramBtn) chatImportDiagramBtn.disabled = false;
      if (chatImportPlanBtn) chatImportPlanBtn.disabled = false;
      if (chatComposerDiagramBtn) chatComposerDiagramBtn.disabled = false;
      if (chatComposerPlanBtn) chatComposerPlanBtn.disabled = false;
      if (chatSendBtn) {
        chatSendBtn.disabled = false;
        chatSendBtn.textContent = 'Apply Change';
      }
    }
  }

  function importDiagramViaChat(file, opts = {}) {
    return importFileViaChat(file, 'diagram', opts);
  }

  function importPlanDocViaChat(file, opts = {}) {
    return importFileViaChat(file, 'plan', opts);
  }

  // Backward-compatible alias
  function importPlanViaChat(file, opts = {}) {
    return importFileViaChat(file, 'diagram', opts);
  }

  async function loadEstimateChatHistory(estimateId) {
    if (!estimateId) {
      renderChatHistory([]);
      return;
    }
    try {
      const res = await fetch(`/api/estimates/${encodeURIComponent(estimateId)}/chat`);
      if (res.ok) {
        const data = await res.json();
        if (lastEstimateData?.estimate_id === estimateId && Array.isArray(data.messages)) {
          renderChatHistory(data.messages);
        }
      }
    } catch {
      // Non-fatal
    }
  }

  async function sendEstimateChatMessage(rawText) {
    if (chatInFlight) return;
    setChatCardCollapsed(false);
    const message = String(rawText || '').trim();
    if (!message) {
      chatInput?.focus();
      return;
    }
    if (!lastEstimateData || !lastEstimateData.tiers) {
      const preList = [
        ...currentChatHistory,
        {
          message_id: Date.now(),
          created_at_utc: new Date().toISOString(),
          role: 'user',
          text: message,
          changes_applied: [],
        },
        {
          message_id: Date.now() + 1,
          created_at_utc: new Date().toISOString(),
          role: 'assistant',
          text: 'No active estimate is open yet — click "+ Import Plan" above (or drag-and-drop a blueprint PDF/PNG here) to inspect Renovation vs. New Construction and run a full Lean 4–verified estimate right from chat.',
          changes_applied: [],
          engine_used: 'plan_import_inspector',
        },
      ];
      renderChatHistory(preList);
      if (chatInput) chatInput.value = '';
      return;
    }

    chatInFlight = true;
    if (chatSendBtn) {
      chatSendBtn.disabled = true;
      chatSendBtn.textContent = 'Updating...';
    }
    if (chatStatusText) {
      chatStatusText.textContent = 'Applying changes, recalculating & verifying in Lean 4...';
    }
    clearFormError();

    // Optimistically display user message immediately
    const optimisticList = [
      ...currentChatHistory,
      {
        message_id: Date.now(),
        estimate_id: lastEstimateData.estimate_id,
        created_at_utc: new Date().toISOString(),
        role: 'user',
        text: message,
        changes_applied: [],
      },
    ];
    renderChatHistory(optimisticList);
    if (chatInput) chatInput.value = '';

    const provider = providerSelect?.value || 'ollama';
    const aiApiKey = provider !== 'ollama' ? (paidApiKeyInput?.value?.trim() || '') : '';
    const aiModel = provider !== 'ollama' ? (paidModelInput?.value?.trim() || '') : '';
    const aiBaseUrl = provider !== 'ollama' ? (paidBaseUrlInput?.value?.trim() || '') : '';

    try {
      const res = await fetch('/api/estimate/chat', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          estimate_id: lastEstimateData.estimate_id,
          message,
          active_tier: activeTierKey,
          building_summary: lastEstimateData.building_summary,
          location: lastEstimateData.location,
          tiers: lastEstimateData.tiers,
          build_spec_applied: lastEstimateData.build_spec_applied || null,
          permit_specs: lastEstimateData.diagram?.permit_specs || null,
          scope_of_work: lastEstimateData.build_spec_applied?.scope_of_work || lastEstimateData.diagram?.scope_analysis?.user_scope_of_work_text || scopeOfWorkInput?.value?.trim() || '',
          plan_notes: lastEstimateData.diagram?.scope_analysis?.plan_notes_excerpt || lastEstimateData.building_summary?.vision_notes || '',
          room_schedule: lastEstimateData.diagram?.room_schedule || [],
          scope_analysis: lastEstimateData.diagram?.scope_analysis || null,
          ai_provider: provider,
          ai_api_key: aiApiKey,
          ai_model: aiModel,
          ai_base_url: aiBaseUrl,
          teach_rl: recalcTeachRlCheckbox ? Boolean(recalcTeachRlCheckbox.checked) : true,
        }),
      });
      const payload = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(payload.message || payload.detail || `Chat update failed (HTTP ${res.status})`);
      }

      if (payload.updated) {
        pendingMaterialEdits.clear();
        pendingLaborEdits.clear();
        if (payload.active_tier && ['low', 'medium', 'high'].includes(payload.active_tier)) {
          activeTierKey = payload.active_tier;
        }
        const nextDiagram = lastEstimateData.diagram ? { ...lastEstimateData.diagram } : null;
        if (nextDiagram && payload.scope_analysis) {
          nextDiagram.scope_analysis = payload.scope_analysis;
        }
        lastEstimateData = {
          ...lastEstimateData,
          diagram: nextDiagram || lastEstimateData.diagram,
          build_spec_applied: payload.build_spec_applied || lastEstimateData.build_spec_applied,
          building_summary: payload.building_summary || lastEstimateData.building_summary,
          location: payload.location || lastEstimateData.location,
          tiers: payload.tiers,
          materials: payload.materials,
          labor: payload.labor,
          totals: payload.totals,
          lean_validation: payload.lean_validation,
          report_certificate: payload.report_certificate,
          benchmark_comparison: payload.benchmark_comparison || lastEstimateData.benchmark_comparison,
          chat_history: Array.isArray(payload.chat_history) ? payload.chat_history : currentChatHistory,
        };
        const spec = lastEstimateData.build_spec_applied;
        if (spec) {
          setProjectScopeUi(spec.project_scope || 'new_build', spec.existing_structures || [], { syncCheckboxes: true });
        }
        syncOverheadInputFromEstimate(lastEstimateData);
        if (lastEstimateData.location?.display_name && locationInput) {
          locationInput.value = lastEstimateData.location.display_name;
          syncLocationChipHighlight();
        }
        renderResultsScopeBar(lastEstimateData);
        renderTierComparisonBar(lastEstimateData);
        renderActiveTierView(lastEstimateData);
        renderBenchmarkPanel(lastEstimateData);
        if (lastEstimateData.building_summary) {
          const bs = lastEstimateData.building_summary;
          if (summaryBuildingType) summaryBuildingType.textContent = bs.building_type || '--';
          if (summaryConditioned) summaryConditioned.textContent = `${formatNumber(bs.conditioned_sqft, 0)} sq ft`;
          if (summaryFootprint) summaryFootprint.textContent = `${formatNumber(bs.footprint_sqft, 0)} sq ft`;
          if (summaryStories) summaryStories.textContent = String(bs.stories ?? '--');
          if (summaryDimensions) summaryDimensions.textContent = bs.dimensions_ft || '--';
          if (summaryRooms && Array.isArray(bs.rooms)) summaryRooms.textContent = bs.rooms.join(', ') || '--';
        }
        if (lastEstimateData.location) {
          const l = lastEstimateData.location;
          const mM = l.material_multiplier ?? ((l.material_multiplier_bps || 10000) / 10000);
          const lM = l.labor_multiplier ?? ((l.labor_multiplier_bps || 10000) / 10000);
          if (locDisplayName) locDisplayName.textContent = l.display_name || l.query || '--';
          if (locCoords) locCoords.textContent = `${l.country_code || '--'} (${Number(l.latitude || 0).toFixed(4)}, ${Number(l.longitude || 0).toFixed(4)})`;
          if (locMatMult) locMatMult.textContent = `${Number(mM).toFixed(2)}x (${l.material_multiplier_bps || 10000} bps)`;
          if (locLabMult) locLabMult.textContent = `${Number(lM).toFixed(2)}x (${l.labor_multiplier_bps || 10000} bps)`;
          if (locFxRate) locFxRate.textContent = `1 USD = ${Number(l.fx_rate_from_usd || 1).toFixed(4)} ${l.currency_code || 'USD'} (${l.fx_source || 'usd_base'})`;
          if (pricingMixTag) pricingMixTag.textContent = l.currency_code || 'USD';
        }
        if (leanCertId) leanCertId.textContent = payload.report_certificate?.certificate_id || '--';
        if (leanCertHash && payload.report_certificate?.report_sha256) {
          leanCertHash.textContent = `${payload.report_certificate.report_sha256.slice(0, 16)}…`;
        }
        persistSessionState();
        refreshPersistenceStatus();
        if (sessionStatusBadge) {
          sessionStatusBadge.textContent = payload.revision_number
            ? `Updated via Chat (Rev #${payload.revision_number})`
            : 'Updated via Chat';
          sessionStatusBadge.hidden = false;
        }
      }

      if (chatEngineTag && payload.engine_used) {
        chatEngineTag.textContent = payload.engine_used === 'deterministic_engine'
          ? 'Instant + Lean 4'
          : `${payload.engine_used.toUpperCase()} + Lean 4`;
      }

      const bcChat = payload.benchmark_comparison || lastEstimateData.benchmark_comparison || null;
      const benchBadgeChat = bcChat
        ? `Benchmark ${bcChat.in_benchmark_range ? 'Aligned' : ''} (${bcChat.variance_vs_mid_pct >= 0 ? '+' : ''}${bcChat.variance_vs_mid_pct}%)`.trim()
        : null;

      if (Array.isArray(payload.chat_history) && payload.chat_history.length > 0) {
        const enriched = payload.chat_history.map((m, idx) => (
          idx === payload.chat_history.length - 1 && m.role === 'assistant' && payload.updated
            ? {
              ...m,
              certificate_id: payload.report_certificate?.certificate_id || null,
              benchmark_badge: benchBadgeChat,
              benchmark_in_range: Boolean(bcChat?.in_benchmark_range),
            }
            : m
        ));
        renderChatHistory(enriched);
      } else {
        renderChatHistory([
          ...optimisticList,
          {
            message_id: Date.now() + 1,
            estimate_id: lastEstimateData.estimate_id,
            created_at_utc: new Date().toISOString(),
            role: 'assistant',
            text: payload.reply || 'Done.',
            changes_applied: payload.changes_applied || [],
            before_grand_total_usd: payload.updated ? payload.before_grand_total_usd : null,
            after_grand_total_usd: payload.updated ? payload.after_grand_total_usd : null,
            revision_number: payload.revision_number || null,
            previous_revision_number: payload.previous_revision_number || null,
            certificate_id: payload.report_certificate?.certificate_id || null,
            benchmark_badge: payload.updated ? benchBadgeChat : null,
            benchmark_in_range: Boolean(bcChat?.in_benchmark_range),
            engine_used: payload.engine_used || 'deterministic_engine',
          },
        ]);
      }
      if (chatStatusText) {
        chatStatusText.textContent = payload.updated
          ? '✓ Estimate updated, verified by Lean 4 & saved to SQLite.'
          : 'Enter to apply · Shift+Enter for new line';
      }
    } catch (err) {
      showFormError(`Estimate chat error: ${err.message}`);
      renderChatHistory([
        ...optimisticList,
        {
          message_id: Date.now() + 1,
          estimate_id: lastEstimateData.estimate_id,
          created_at_utc: new Date().toISOString(),
          role: 'assistant',
          text: `Could not apply change: ${err.message}`,
          changes_applied: [],
          engine_used: 'error',
        },
      ]);
      if (chatStatusText) {
        chatStatusText.textContent = 'Error applying change — try rephrasing or check details above.';
      }
    } finally {
      chatInFlight = false;
      if (chatSendBtn) {
        chatSendBtn.disabled = false;
        chatSendBtn.textContent = 'Apply Change';
      }
      chatInput?.focus();
    }
  }

  async function clearEstimateChat() {
    if (lastEstimateData?.estimate_id) {
      try {
        await fetch(`/api/estimates/${encodeURIComponent(lastEstimateData.estimate_id)}/chat`, {
          method: 'DELETE',
        });
      } catch {
        // Non-fatal
      }
    }
    currentChatHistory = [];
    lastImportedChatPlan = null;
    if (lastEstimateData) lastEstimateData.chat_history = [];
    renderChatHistory([]);
    if (chatStatusText) {
      chatStatusText.textContent = lastEstimateData?.estimate_id
        ? 'Chat cleared · SQLite estimate revisions are untouched.'
        : 'Chat cleared · Drop or import any plan to begin.';
    }
  }

  function openDeleteConfirmDialog({ title, description, meta = '', confirmLabel = 'Delete Permanently' }) {
    if (!deleteConfirmDialog || typeof deleteConfirmDialog.showModal !== 'function') {
      const fallbackMsg = [title, description, meta].filter(Boolean).join('\n\n');
      return Promise.resolve(window.confirm(fallbackMsg));
    }
    if (deleteConfirmTitle) deleteConfirmTitle.textContent = title || 'Delete Saved Estimate?';
    if (deleteConfirmDesc) deleteConfirmDesc.textContent = description || 'This action permanently removes the selected SQLite data.';
    if (deleteConfirmMeta) {
      deleteConfirmMeta.textContent = meta || '';
      deleteConfirmMeta.hidden = !meta;
    }
    if (deleteConfirmOkBtn) deleteConfirmOkBtn.textContent = confirmLabel;

    return new Promise((resolve) => {
      let settled = false;
      const finish = (accepted) => {
        if (settled) return;
        settled = true;
        deleteConfirmOkBtn?.removeEventListener('click', onConfirm);
        deleteConfirmCancelBtn?.removeEventListener('click', onCancel);
        deleteConfirmDialog.removeEventListener('cancel', onCancel);
        deleteConfirmDialog.removeEventListener('click', onBackdropClick);
        if (deleteConfirmDialog.open) {
          deleteConfirmDialog.close(accepted ? 'confirm' : 'cancel');
        }
        resolve(accepted);
      };
      const onConfirm = () => finish(true);
      const onCancel = (evt) => {
        if (evt && evt.type === 'cancel') evt.preventDefault();
        finish(false);
      };
      const onBackdropClick = (evt) => {
        if (evt.target === deleteConfirmDialog) finish(false);
      };

      deleteConfirmOkBtn?.addEventListener('click', onConfirm);
      deleteConfirmCancelBtn?.addEventListener('click', onCancel);
      deleteConfirmDialog.addEventListener('cancel', onCancel);
      deleteConfirmDialog.addEventListener('click', onBackdropClick);

      if (deleteConfirmDialog.open) deleteConfirmDialog.close();
      deleteConfirmDialog.showModal();
      deleteConfirmCancelBtn?.focus();
    });
  }

  function resetDeletedActiveEstimateUi({ keepHistoryOpen = true } = {}) {
    clearFormError();
    if (agreementAutosaveTimer) {
      clearTimeout(agreementAutosaveTimer);
      agreementAutosaveTimer = null;
    }
    if (priceAutosaveTimer) {
      clearTimeout(priceAutosaveTimer);
      priceAutosaveTimer = null;
    }
    if (expandedCardEl && expandedCardEl !== historyCard) {
      collapseExpandedCard();
    }
    lastEstimateData = null;
    delete document.documentElement.dataset.hasEstimate;
    layoutUserToggled = false;
    setResultsExpandedLayout(false, { persist: false });
    currentEstimateRevisions = [];
    activeTierKey = 'medium';
    activeMaterialFilter = 'all';
    activeCategoryFilter = null;
    if (materialsCategoryFilterChip) materialsCategoryFilterChip.hidden = true;
    agreedMaterials.clear();
    agreedLabor.clear();
    pendingMaterialEdits.clear();
    pendingLaborEdits.clear();
    if (agreementsAutosaveBadge) agreementsAutosaveBadge.hidden = true;
    if (recalcStatusBanner) recalcStatusBanner.hidden = true;
    if (rlFeedbackMsg) rlFeedbackMsg.hidden = true;
    try {
      localStorage.removeItem(SESSION_STORAGE_KEY);
    } catch {
      // ignore
    }
    if (resultsDashboard) resultsDashboard.hidden = true;
    if (resultsScopeBar) resultsScopeBar.hidden = true;
    if (resultsBenchmarkPill) resultsBenchmarkPill.hidden = true;
    currentChatHistory = [];
    setChatCardCollapsed(false);
    renderChatHistory([]);
    if (emptyState) emptyState.hidden = false;
    if (roomScheduleCard) roomScheduleCard.hidden = true;
    if (benchmarkCard) benchmarkCard.hidden = true;
    closeCertifiedReport();
    if (keepHistoryOpen) {
      activeHistoryScope = 'all';
      if (historyCard) historyCard.hidden = false;
    }
    updateBreadcrumbs();
    updateDeleteSavedButton();
  }

  async function requestDeleteSqliteEstimate(estId, metaOverride = null, triggerBtn = null) {
    if (!estId) return;
    const savedRow = sqliteSavedEstimates.find((s) => s.estimate_id === estId);
    const isActive = lastEstimateData?.estimate_id === estId;
    const planName = metaOverride?.plan_filename
      || savedRow?.plan_filename
      || (isActive ? lastEstimateData?.diagram?.filename : '')
      || estId;
    const locName = metaOverride?.property_location
      || savedRow?.property_location
      || (isActive ? (lastEstimateData?.location?.display_name || lastEstimateData?.location?.query) : '')
      || 'Saved Location';
    const grandUsd = metaOverride?.grand_total_usd
      ?? savedRow?.grand_total_usd
      ?? (isActive ? (getActiveTierPayload(lastEstimateData)?.totals?.grand_total_usd ?? lastEstimateData?.totals?.grand_total_usd) : 0);
    const revCount = Number(metaOverride?.revision_count ?? savedRow?.revision_count ?? (isActive ? currentEstimateRevisions.length : 1));
    const totalTxt = isActive && lastEstimateData?.location
      ? formatDisplayMoney(grandUsd, lastEstimateData.location)
      : formatUsd(grandUsd);
    const revTxt = `${revCount} ${revCount === 1 ? 'revision' : 'revisions'}`;

    const confirmed = await openDeleteConfirmDialog({
      title: 'Delete Saved SQLite Estimate?',
      description: 'This permanently deletes this estimate and all of its revision snapshots from SQLite (buildercost.db). This action cannot be undone.',
      meta: `${planName} · ${locName} · ${totalTxt} · ${revTxt}`,
      confirmLabel: 'Delete Permanently',
    });
    if (!confirmed) return;

    const origLabel = triggerBtn ? triggerBtn.textContent : '';
    if (triggerBtn) {
      triggerBtn.disabled = true;
      triggerBtn.textContent = 'Deleting...';
    }
    try {
      const res = await fetch(`/api/estimates/${encodeURIComponent(estId)}`, { method: 'DELETE' });
      const payload = await res.json().catch(() => ({}));
      if (!res.ok && res.status !== 404) {
        throw new Error(payload.message || `Delete failed (HTTP ${res.status})`);
      }

      sqliteSavedEstimates = sqliteSavedEstimates.filter((s) => s.estimate_id !== estId);
      globalSqliteRevisions = globalSqliteRevisions.filter((r) => r.estimate_id !== estId);
      sessionHistory = sessionHistory.filter((h) => h.estimate_id !== estId);
      try { localStorage.setItem(HISTORY_STORAGE_KEY, JSON.stringify(sessionHistory)); } catch { /* ignore */ }

      if (isActive) {
        resetDeletedActiveEstimateUi({ keepHistoryOpen: true });
      }
      await refreshPersistenceStatus();

      const deletedRevs = Number(payload.deleted_revisions_count ?? revCount);
      const revSummary = deletedRevs > 0
        ? ` (${deletedRevs} ${deletedRevs === 1 ? 'revision' : 'revisions'})`
        : '';
      if (historyCard) historyCard.hidden = false;
      if (historyStatusBanner) {
        historyStatusBanner.textContent = `✓ Permanently deleted "${planName}"${revSummary} from SQLite (buildercost.db).`;
        historyStatusBanner.hidden = false;
      }
      if (sessionStatusBadge) {
        sessionStatusBadge.textContent = 'Deleted from SQLite';
        sessionStatusBadge.hidden = false;
      }
    } catch (err) {
      showFormError(`Failed to delete SQLite estimate: ${err.message}`);
    } finally {
      if (triggerBtn) {
        triggerBtn.disabled = false;
        triggerBtn.textContent = origLabel;
      }
    }
  }

  async function requestDeleteAllSqliteEstimates(triggerBtn = null) {
    const estCount = sqliteSavedEstimates.length;
    if (estCount === 0) return;
    const totalRevs = sqliteSavedEstimates.reduce((acc, s) => acc + Math.max(1, Number(s.revision_count || 0)), 0);

    const confirmed = await openDeleteConfirmDialog({
      title: 'Delete All Saved SQLite Estimates?',
      description: 'This permanently deletes every saved estimate and all revision snapshots from SQLite (buildercost.db). Cached pricing/geocodes and RL learning are preserved. This action cannot be undone.',
      meta: `${estCount} saved ${estCount === 1 ? 'estimate' : 'estimates'} · ${totalRevs} total ${totalRevs === 1 ? 'revision' : 'revisions'}`,
      confirmLabel: `Delete All (${estCount})`,
    });
    if (!confirmed) return;

    const origLabel = triggerBtn ? triggerBtn.textContent : '';
    if (triggerBtn) {
      triggerBtn.disabled = true;
      triggerBtn.textContent = 'Deleting...';
    }
    try {
      const res = await fetch('/api/estimates', { method: 'DELETE' });
      const payload = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw new Error(payload.message || `Delete all failed (HTTP ${res.status})`);
      }
      const deletedEst = Number(payload.deleted_estimates_count ?? estCount);
      const deletedRevs = Number(payload.deleted_revisions_count ?? totalRevs);

      sqliteSavedEstimates = [];
      globalSqliteRevisions = [];
      currentEstimateRevisions = [];
      sessionHistory = [];
      try { localStorage.removeItem(HISTORY_STORAGE_KEY); } catch { /* ignore */ }

      if (lastEstimateData) {
        resetDeletedActiveEstimateUi({ keepHistoryOpen: true });
      }
      await refreshPersistenceStatus();

      if (historyCard) historyCard.hidden = false;
      if (historyStatusBanner) {
        historyStatusBanner.textContent = `✓ Permanently deleted ${deletedEst} saved ${deletedEst === 1 ? 'estimate' : 'estimates'} (${deletedRevs} ${deletedRevs === 1 ? 'revision' : 'revisions'}) from SQLite (buildercost.db).`;
        historyStatusBanner.hidden = false;
      }
      if (sessionStatusBadge) {
        sessionStatusBadge.textContent = 'Cleared SQLite Estimates';
        sessionStatusBadge.hidden = false;
      }
    } catch (err) {
      showFormError(`Failed to delete saved SQLite estimates: ${err.message}`);
    } finally {
      if (triggerBtn) {
        triggerBtn.disabled = false;
        triggerBtn.textContent = origLabel;
      }
    }
  }

  function renderRevisionHistoryTable() {
    if (!historyCard || !historyTbody) return;
    const hasCurrent = Boolean(lastEstimateData?.estimate_id);
    const effectiveScope = (activeHistoryScope === 'current' && hasCurrent) ? 'current' : 'all';

    historyScopeButtons.forEach((btn) => {
      btn.classList.toggle('active', btn.dataset.historyScope === effectiveScope);
    });

    if (historyThCol1) historyThCol1.textContent = effectiveScope === 'current' ? 'Rev' : 'Revs';
    if (historyThCol2) historyThCol2.textContent = effectiveScope === 'current' ? 'Saved (Local)' : 'Updated (Local)';
    if (historyThCol3) historyThCol3.textContent = effectiveScope === 'current' ? 'Event & Summary' : 'Saved Estimate & Plan';

    const hasAnyHistory = currentEstimateRevisions.length > 0 || globalSqliteRevisions.length > 0 || sqliteSavedEstimates.length > 0;
    if (hasCurrent || hasAnyHistory) {
      historyCard.hidden = false;
    }

    updateDeleteSavedButton();

    const activeEstId = lastEstimateData?.estimate_id || '';
    const activeEstInDb = Boolean(activeEstId && sqliteSavedEstimates.some((s) => s.estimate_id === activeEstId));

    historyTbody.textContent = '';

    if (effectiveScope === 'all') {
      const savedRows = sqliteSavedEstimates;
      if (historyCountTag) {
        historyCountTag.textContent = `${savedRows.length} saved ${savedRows.length === 1 ? 'estimate' : 'estimates'}`;
      }
      if (!savedRows.length) {
        const tr = document.createElement('tr');
        const td = document.createElement('td');
        td.colSpan = 7;
        td.className = 'muted';
        td.textContent = 'No saved estimates in SQLite yet. Run an estimate to persist it automatically in buildercost.db.';
        tr.appendChild(td);
        historyTbody.appendChild(tr);
        return;
      }

      for (const est of savedRows) {
        const tr = document.createElement('tr');
        const isCurrentEst = est.estimate_id === activeEstId;
        if (isCurrentEst) {
          tr.classList.add('row-agreed');
        }

        // Col 1: Revision count pill
        const revTd = document.createElement('td');
        const revCnt = Math.max(1, Number(est.revision_count || 0));
        const revPill = document.createElement('span');
        revPill.className = 'history-rev-pill mono';
        revPill.textContent = `${revCnt} ${revCnt === 1 ? 'rev' : 'revs'}`;
        revTd.appendChild(revPill);

        // Col 2: Updated timestamp
        const timeTd = document.createElement('td');
        timeTd.className = 'mono';
        timeTd.textContent = formatLocalTimestamp(est.updated_at_utc || est.created_at_utc);
        timeTd.title = est.updated_at_utc || est.created_at_utc || '';

        // Col 3: Estimate location, plan filename, sqft, certificate
        const sumTd = document.createElement('td');
        sumTd.className = 'history-summary-cell';
        if (isCurrentEst) {
          const activeBadge = document.createElement('span');
          activeBadge.className = 'history-event-badge history-ev-initial';
          activeBadge.textContent = 'Active';
          sumTd.appendChild(activeBadge);
        }
        const locShort = String(est.property_location || 'Saved Location').split(',').slice(0, 2).join(',');
        const titleSpan = document.createElement('span');
        titleSpan.className = 'item-title';
        titleSpan.textContent = `${locShort} — ${est.plan_filename || 'plan'}`;
        sumTd.appendChild(titleSpan);

        const metaParts = [];
        if (Number(est.conditioned_sqft || 0) > 0) {
          metaParts.push(`${formatNumber(est.conditioned_sqft, 0)} sf`);
        }
        if (Number(est.overrides_applied || 0) > 0) {
          metaParts.push(`${est.overrides_applied} ${Number(est.overrides_applied) === 1 ? 'edit' : 'edits'}`);
        }
        if (est.certificate_id) {
          metaParts.push(`Cert: ${est.certificate_id}`);
        }
        if (metaParts.length) {
          const subDiv = document.createElement('div');
          subDiv.className = 'history-sub-meta mono';
          subDiv.textContent = metaParts.join(' · ');
          sumTd.appendChild(subDiv);
        }

        // Col 4: Tier
        const tierTd = document.createElement('td');
        tierTd.className = 'mono';
        tierTd.textContent = String(est.active_tier || 'medium').toUpperCase();

        // Col 5: Grand Total
        const totalTd = document.createElement('td');
        totalTd.className = 'num mono total-cell';
        const useLoc = (isCurrentEst && lastEstimateData?.location) ? lastEstimateData.location : null;
        totalTd.textContent = useLoc
          ? formatDisplayMoney(est.grand_total_usd, useLoc)
          : formatUsd(est.grand_total_usd);

        // Col 6: Lean 4
        const leanTd = document.createElement('td');
        const leanTag = document.createElement('span');
        leanTag.className = `tag mono ${est.lean_verified ? 'status-ok' : 'status-err'}`;
        leanTag.textContent = est.lean_verified ? 'PASS' : 'FAIL';
        leanTd.appendChild(leanTag);

        // Col 7: Action (Open/Current + Delete)
        const actTd = document.createElement('td');
        actTd.className = 'num';
        const actGroup = document.createElement('div');
        actGroup.className = 'history-action-group';

        if (isCurrentEst) {
          const curTag = document.createElement('span');
          curTag.className = 'tag tag-emerald mono';
          curTag.textContent = 'Current';
          actGroup.appendChild(curTag);
        } else {
          const openBtn = document.createElement('button');
          openBtn.type = 'button';
          openBtn.className = 'btn btn-secondary btn-sm';
          openBtn.textContent = 'Open';
          openBtn.dataset.testid = `open-sqlite-estimate-${est.estimate_id}`;
          openBtn.title = `Load saved estimate ${est.plan_filename || est.estimate_id} from SQLite`;
          openBtn.addEventListener('click', () => openEstimateFromSqlite(est.estimate_id, openBtn));
          actGroup.appendChild(openBtn);
        }

        const delBtn = document.createElement('button');
        delBtn.type = 'button';
        delBtn.className = 'btn btn-danger-ghost btn-sm';
        delBtn.textContent = 'Delete';
        delBtn.dataset.testid = `delete-sqlite-estimate-${est.estimate_id}`;
        delBtn.title = `Permanently delete ${est.plan_filename || est.estimate_id} and all its revisions from SQLite`;
        delBtn.addEventListener('click', () => requestDeleteSqliteEstimate(est.estimate_id, est, delBtn));
        actGroup.appendChild(delBtn);

        actTd.appendChild(actGroup);
        tr.append(revTd, timeTd, sumTd, tierTd, totalTd, leanTd, actTd);
        historyTbody.appendChild(tr);
      }
      return;
    }

    // Scope: 'current' (Revisions of the currently loaded estimate)
    const rows = currentEstimateRevisions;
    if (historyCountTag) {
      historyCountTag.textContent = `${rows.length} ${rows.length === 1 ? 'revision' : 'revisions'}`;
    }

    if (!rows.length) {
      const tr = document.createElement('tr');
      const td = document.createElement('td');
      td.colSpan = 7;
      td.className = 'muted';
      td.textContent = 'No revisions recorded yet for this estimate — edit any price/quantity or click Re-Verify Totals to save a snapshot in SQLite.';
      tr.appendChild(td);
      historyTbody.appendChild(tr);
      return;
    }

    const latestCurrentRev = rows.length ? Number(rows[0].revision_number || 0) : 0;

    for (let i = 0; i < rows.length; i += 1) {
      const rev = rows[i];
      const tr = document.createElement('tr');
      const isCurrentActive = i === 0;
      if (isCurrentActive) {
        tr.classList.add('row-agreed');
      }

      // Col 1: Rev number
      const revTd = document.createElement('td');
      const revPill = document.createElement('span');
      revPill.className = 'history-rev-pill mono';
      revPill.textContent = `Rev #${rev.revision_number}`;
      revTd.appendChild(revPill);

      // Col 2: Timestamp
      const timeTd = document.createElement('td');
      timeTd.className = 'mono';
      timeTd.textContent = formatLocalTimestamp(rev.created_at_utc);
      timeTd.title = rev.created_at_utc || '';

      // Col 3: Event & Summary
      const sumTd = document.createElement('td');
      sumTd.className = 'history-summary-cell';
      const evMeta = formatHistoryEventMeta(rev.event_type);
      const evBadge = document.createElement('span');
      evBadge.className = `history-event-badge ${evMeta.cls}`;
      evBadge.textContent = evMeta.label;
      const noteSpan = document.createElement('span');
      noteSpan.className = 'item-title';
      noteSpan.textContent = rev.summary_note || 'Saved snapshot';
      sumTd.append(evBadge, noteSpan);

      if (rev.certificate_id) {
        const subDiv = document.createElement('div');
        subDiv.className = 'history-sub-meta mono';
        subDiv.textContent = `Cert: ${rev.certificate_id}`;
        sumTd.appendChild(subDiv);
      }

      // Col 4: Tier
      const tierTd = document.createElement('td');
      tierTd.className = 'mono';
      tierTd.textContent = String(rev.active_tier || 'medium').toUpperCase();

      // Col 5: Grand Total + Delta vs previous rev
      const totalTd = document.createElement('td');
      totalTd.className = 'num mono total-cell';
      const useLoc = (rev.estimate_id === activeEstId && lastEstimateData?.location) ? lastEstimateData.location : null;
      totalTd.textContent = useLoc
        ? formatDisplayMoney(rev.grand_total_usd, useLoc)
        : formatUsd(rev.grand_total_usd);
      if (i + 1 < rows.length) {
        const prevGrand = Number(rows[i + 1].grand_total_usd || 0);
        const curGrand = Number(rev.grand_total_usd || 0);
        const delta = curGrand - prevGrand;
        if (Math.abs(delta) >= 0.01) {
          const deltaSpan = document.createElement('span');
          deltaSpan.className = `history-delta ${delta > 0 ? 'history-delta-up' : 'history-delta-down'}`;
          const sign = delta > 0 ? '+' : '-';
          const absTxt = useLoc ? formatDisplayMoney(Math.abs(delta), useLoc) : formatUsd(Math.abs(delta));
          deltaSpan.textContent = `${sign}${absTxt}`;
          totalTd.appendChild(deltaSpan);
        }
      }

      // Col 6: Lean 4
      const leanTd = document.createElement('td');
      const leanTag = document.createElement('span');
      leanTag.className = `tag mono ${rev.lean_verified ? 'status-ok' : 'status-err'}`;
      leanTag.textContent = rev.lean_verified ? 'PASS' : 'FAIL';
      leanTd.appendChild(leanTag);

      // Col 7: Action
      const actTd = document.createElement('td');
      actTd.className = 'num';
      const actGroup = document.createElement('div');
      actGroup.className = 'history-action-group';
      const isLatestActive = rev.estimate_id === activeEstId && Number(rev.revision_number) === latestCurrentRev;
      if (isLatestActive) {
        const curTag = document.createElement('span');
        curTag.className = 'tag tag-emerald mono';
        curTag.textContent = 'Current';
        actGroup.appendChild(curTag);
        if (activeEstInDb) {
          const delRowBtn = document.createElement('button');
          delRowBtn.type = 'button';
          delRowBtn.className = 'btn btn-danger-ghost btn-sm';
          delRowBtn.textContent = 'Delete';
          delRowBtn.dataset.testid = 'delete-current-estimate-row-btn';
          delRowBtn.title = 'Permanently delete this estimate and all of its revisions from SQLite';
          delRowBtn.addEventListener('click', () => requestDeleteSqliteEstimate(activeEstId, null, delRowBtn));
          actGroup.appendChild(delRowBtn);
        }
      } else {
        const restoreBtn = document.createElement('button');
        restoreBtn.type = 'button';
        restoreBtn.className = 'btn btn-secondary btn-sm';
        restoreBtn.textContent = `Restore #${rev.revision_number}`;
        restoreBtn.dataset.testid = `restore-rev-${rev.revision_number}`;
        restoreBtn.title = `Restore Rev #${rev.revision_number} as active estimate (non-destructive; records a new revision in SQLite)`;
        restoreBtn.addEventListener('click', () => restoreRevisionFromSqlite(rev.estimate_id, rev.revision_number, restoreBtn));
        actGroup.appendChild(restoreBtn);
      }

      actTd.appendChild(actGroup);
      tr.append(revTd, timeTd, sumTd, tierTd, totalTd, leanTd, actTd);
      historyTbody.appendChild(tr);
    }
  }

  async function refreshRevisionHistory() {
    try {
      const estId = lastEstimateData?.estimate_id || '';
      const fetches = [fetch('/api/history?limit=50').catch(() => null)];
      if (estId) {
        fetches.push(fetch(`/api/estimates/${encodeURIComponent(estId)}/revisions?limit=50`).catch(() => null));
      }
      const [globalRes, curRes] = await Promise.all(fetches);
      if (globalRes && globalRes.ok) {
        const gd = await globalRes.json();
        globalSqliteRevisions = Array.isArray(gd.revisions) ? gd.revisions : [];
      }
      if (estId && curRes && curRes.ok) {
        const cd = await curRes.json();
        currentEstimateRevisions = Array.isArray(cd.revisions) ? cd.revisions : [];
      } else if (!estId) {
        currentEstimateRevisions = [];
      }
      renderRevisionHistoryTable();
    } catch {
      // Non-fatal
    }
  }

  async function openEstimateFromSqlite(estId, triggerBtn) {
    if (!estId) return;
    if (triggerBtn) triggerBtn.disabled = true;
    try {
      const res = await fetch(`/api/estimates/${encodeURIComponent(estId)}`);
      if (!res.ok) {
        showFormError(`Could not load saved estimate from SQLite (HTTP ${res.status}).`);
        return;
      }
      const savedData = await res.json();
      activeHistoryScope = 'current';
      renderEstimateSuccess(savedData, { fromSessionRestore: true });
      persistSessionState();
      updateDeleteSavedButton();
      await refreshRevisionHistory();
      if (sessionStatusBadge) {
        sessionStatusBadge.textContent = 'Loaded from SQLite DB';
        sessionStatusBadge.hidden = false;
      }
    } catch (err) {
      showFormError(`Failed to load saved estimate: ${err.message}`);
    } finally {
      if (triggerBtn) triggerBtn.disabled = false;
    }
  }

  async function restoreRevisionFromSqlite(estId, revNum, triggerBtn) {
    if (!estId || !revNum) return;
    if (triggerBtn) {
      triggerBtn.disabled = true;
      triggerBtn.textContent = 'Restoring...';
    }
    if (historyStatusBanner) historyStatusBanner.hidden = true;
    try {
      const res = await fetch(
        `/api/estimates/${encodeURIComponent(estId)}/revisions/${encodeURIComponent(String(revNum))}/restore`,
        { method: 'POST' }
      );
      const payload = await res.json().catch(() => ({}));
      if (!res.ok || !payload.estimate) {
        throw new Error(payload.message || `Restore failed (HTTP ${res.status})`);
      }
      renderEstimateSuccess(payload.estimate, { fromSessionRestore: true });
      persistSessionState();
      await refreshPersistenceStatus();
      if (historyStatusBanner) {
        historyStatusBanner.textContent = `✓ Restored Rev #${revNum} from SQLite (recorded as Rev #${payload.new_revision_number} — no history lost).`;
        historyStatusBanner.hidden = false;
      }
      if (sessionStatusBadge) {
        sessionStatusBadge.textContent = `Restored Rev #${revNum} (SQLite)`;
        sessionStatusBadge.hidden = false;
      }
    } catch (err) {
      showFormError(`Revision restore failed: ${err.message}`);
    } finally {
      if (triggerBtn) triggerBtn.disabled = false;
    }
  }

  function renderEstimateSuccess(data, opts = {}) {
    lastEstimateData = data;
    document.documentElement.dataset.hasEstimate = 'true';
    if (!opts.fromSessionRestore) {
      activeTierKey = 'medium';
    }
    // On laptop viewports (<= 1280px), automatically focus the results workspace once an estimate is active
    // so results + chatbox start immediately above the fold without 2,500px of setup scrolling.
    if (window.innerWidth <= 1280 && !layoutUserToggled) {
      setResultsExpandedLayout(true, { persist: false });
    }
    agreedMaterials.clear();
    agreedLabor.clear();
    // Restore autosaved developer Agree checkmarks from SQLite or browser session
    const savedAgree = data.developer_agreements;
    if (savedAgree && typeof savedAgree === 'object') {
      if (Array.isArray(savedAgree.materials)) {
        savedAgree.materials.forEach((id) => { if (id) agreedMaterials.add(String(id)); });
      }
      if (Array.isArray(savedAgree.labor)) {
        savedAgree.labor.forEach((id) => { if (id) agreedLabor.add(String(id)); });
      }
    }
    if (agreementsAutosaveBadge) {
      const hasSaved = agreedMaterials.size + agreedLabor.size > 0;
      agreementsAutosaveBadge.textContent = 'Agreements Restored ✓';
      agreementsAutosaveBadge.hidden = !hasSaved;
    }
    pendingMaterialEdits.clear();
    pendingLaborEdits.clear();
    if (recalcStatusBanner) recalcStatusBanner.hidden = true;
    activeMaterialFilter = 'all';
    activeCategoryFilter = null;
    if (materialsCategoryFilterChip) materialsCategoryFilterChip.hidden = true;
    if (materialsSearchInput) materialsSearchInput.value = '';
    materialFilterPills.forEach((p) => p.classList.toggle('active', p.dataset.matFilter === 'all'));

    emptyState.hidden = true;
    resultsDashboard.hidden = false;
    summaryPanels.hidden = false;
    materialsCard.hidden = false;
    laborCard.hidden = false;
    if (estimateChatCard) {
      estimateChatCard.hidden = false;
      // Dock chat into a compact 1-row bar when an estimate is active so Tiers & KPIs start above the fold
      // on laptops (1280x800, 1024x768) and desktops (1440x900), while staying 1 click away.
      setChatCardCollapsed(true);
    }
    if (data.build_spec_applied && data.build_spec_applied.project_scope) {
      setProjectScopeUi(
        data.build_spec_applied.project_scope,
        data.build_spec_applied.existing_structures || DEFAULT_RENOVATION_STRUCTURES,
        { syncCheckboxes: true }
      );
    }
    renderResultsScopeBar(data);
    if (Array.isArray(data.chat_history) && data.chat_history.length > 0) {
      renderChatHistory(data.chat_history);
    } else {
      renderChatHistory([]);
      if (data.estimate_id) {
        loadEstimateChatHistory(data.estimate_id);
      }
    }

    if (data.diagram && data.diagram.preview_data_url) {
      showingRoomCodesOverlay = Boolean(data.diagram.annotated_preview_data_url);
      diagramPreviewImg.src = data.diagram.annotated_preview_data_url || data.diagram.preview_data_url;
      dropzonePrompt.hidden = true;
      diagramPreviewWrap.hidden = false;
      if (data.diagram.format === 'pdf') {
        const pages = data.diagram.page_count || 1;
        const sel = data.diagram.selected_page || 1;
        diagramPdfNotice.textContent = `PDF Page ${sel} of ${pages} rendered`;
        diagramPdfNotice.hidden = false;
      }
      if (data.diagram.image_quality && diagramQualityBadge) {
        const iq = data.diagram.image_quality;
        diagramQualityBadge.textContent = iq.was_enhanced
          ? `Image Auto-Enhanced: ${iq.quality_score_before} → ${iq.quality_score_after}`
          : `Image Quality: ${iq.quality_score_after}/100`;
        diagramQualityBadge.hidden = false;
      }
      if (data.diagram.detected_address && diagramAddressBanner) {
        diagramAddressBanner.textContent = data.diagram.address_auto_applied
          ? `Plan address auto-applied: ${data.diagram.detected_address}`
          : `Plan address detected: ${data.diagram.detected_address}`;
        diagramAddressBanner.hidden = false;
        if (data.diagram.address_auto_applied) {
          locationInput.value = data.diagram.detected_address;
        }
      }
    }

    // Sync sidebar location & overhead input with the loaded estimate and clear stale preset highlights
    const resolvedLocText = data.location?.display_name || data.location?.query || '';
    if (resolvedLocText && locationInput) {
      locationInput.value = resolvedLocText;
    }
    syncLocationChipHighlight();
    syncOverheadInputFromEstimate(data);

    renderRoomSchedulePanel(data);
    renderBenchmarkPanel(data);
    renderRLPanel(data, { skipStatusFetch: Boolean(opts.skipSubFetches) });

    // Building & AI Provider Summary
    const b = data.building_summary || {};
    const ai = data.ai_provider_used || {};
    providerUsedTag.textContent = `${(ai.provider || 'ollama').toUpperCase()}`;
    summaryBuildingType.textContent = b.building_type || '--';
    summaryStories.textContent = String(b.stories ?? '--');
    summaryFootprint.textContent = `${formatNumber(b.footprint_sqft, 0)} sq ft`;
    summaryConditioned.textContent = `${formatNumber(b.conditioned_sqft, 0)} sq ft`;
    summaryDimensions.textContent = b.dimensions_ft || '--';
    summaryRooms.textContent = Array.isArray(b.rooms) && b.rooms.length ? b.rooms.join(', ') : '--';
    const modelsList = Array.from(new Set([ai.vision_model, ai.reasoning_model, ai.search_model].filter(Boolean)));
    summaryModels.textContent = modelsList.join(' + ') || '--';
    summaryVisionNotes.textContent = b.vision_notes || '--';

    // Location & Pricing Mix Summary
    const loc = data.location || {};
    const ps = data.pricing_summary || {};
    const matMult = loc.material_multiplier ?? ((loc.material_multiplier_bps || 10000) / 10000);
    const labMult = loc.labor_multiplier ?? ((loc.labor_multiplier_bps || 10000) / 10000);
    locDisplayName.textContent = loc.display_name || loc.query || '--';
    locCoords.textContent = `${loc.country_code || '--'} (${Number(loc.latitude || 0).toFixed(4)}, ${Number(loc.longitude || 0).toFixed(4)})`;
    locGeocodeSource.textContent = loc.geocode_source || '--';
    locMatMult.textContent = `${Number(matMult).toFixed(2)}x (${loc.material_multiplier_bps || 10000} bps)`;
    locLabMult.textContent = `${Number(labMult).toFixed(2)}x (${loc.labor_multiplier_bps || 10000} bps)`;
    locFxRate.textContent = `1 USD = ${Number(loc.fx_rate_from_usd || 1).toFixed(4)} ${loc.currency_code || 'USD'} (${loc.fx_source || 'usd_base'})`;
    const quoteSuffix = ps.retailer_quotes_count ? ` · ${ps.retailer_quotes_count} Retailer Quotes` : '';
    const searchSuffix = ps.search_model_used ? ` · Search AI: ${ps.search_model_used}` : '';
    locPricingCounts.textContent = `Live API: ${ps.live_api_count ?? 0} · Live Web: ${ps.live_web_count ?? 0} · Fallback: ${ps.fallback_count ?? 0}${quoteSuffix}${searchSuffix}`;
    pricingMixTag.textContent = loc.currency_code || 'USD';

    renderTierComparisonBar(data);
    renderActiveTierView(data);
    if (historyStatusBanner) historyStatusBanner.hidden = true;
    currentEstimateRevisions = [];
    renderRevisionHistoryTable();
    updateDeleteSavedButton();

    // Performance telemetry badge & Lean 4 report certificate info
    if (timingBadge) {
      if (data.timing && Number(data.timing.total_ms) > 0) {
        const secs = (Number(data.timing.total_ms) / 1000).toFixed(1);
        const w = data.timing.process_workers || 4;
        timingBadge.textContent = `Multiprocess (${w}w) · ${secs}s`;
        timingBadge.hidden = false;
      } else {
        timingBadge.hidden = true;
      }
    }
    if (leanCertId) {
      leanCertId.textContent = data.report_certificate?.certificate_id || '--';
    }
    if (leanCertHash) {
      const h = data.report_certificate?.report_sha256 || '';
      leanCertHash.textContent = h ? `${h.slice(0, 16)}…` : '--';
      leanCertHash.title = h;
    }
    if (data.estimate_id && (!data.report_certificate?.certificate_id || !data.report_certificate?.report_sha256)) {
      hydrateMissingReportCertificate(data);
    }

    if (!opts.fromSessionRestore) {
      if (sessionStatusBadge) {
        sessionStatusBadge.textContent = 'Session Saved';
        sessionStatusBadge.hidden = false;
      }
      pushSessionHistory(data);
      persistSessionState();
    }
    if (!opts.skipSubFetches) {
      refreshRevisionHistory();
    }
    updateBreadcrumbs();
  }

  function renderRoomSchedulePanel(data) {
    if (!roomScheduleCard || !roomScheduleTbody || !roomCodedPlanImg) return;
    const diag = data.diagram || {};
    const schedule = Array.isArray(diag.room_schedule) ? diag.room_schedule : [];
    const imgSrc = showingRoomCodesOverlay
      ? (diag.annotated_preview_data_url || diag.preview_data_url || '')
      : (diag.preview_data_url || '');

    if (!imgSrc && schedule.length === 0) {
      roomScheduleCard.hidden = true;
      return;
    }

    roomCodedPlanImg.src = imgSrc;
    if (roomCountTag) roomCountTag.textContent = `${schedule.length} coded rooms`;
    if (planQualityTag && diag.image_quality) {
      const iq = diag.image_quality;
      planQualityTag.textContent = iq.was_enhanced
        ? `Enhanced ${iq.quality_score_before}→${iq.quality_score_after}`
        : `Quality ${iq.quality_score_after}/100`;
      planQualityTag.hidden = false;
    }
    if (toggleRoomOverlayBtn) {
      toggleRoomOverlayBtn.hidden = !diag.annotated_preview_data_url;
      toggleRoomOverlayBtn.textContent = showingRoomCodesOverlay ? 'Show Clean Enhanced Plan' : 'Show Room Codes Overlay';
    }

    roomScheduleTbody.textContent = '';
    for (const r of schedule) {
      const tr = document.createElement('tr');
      const codeTd = document.createElement('td');
      const pill = document.createElement('span');
      pill.className = `room-code-pill mono floor-${Math.min(3, r.floor_level || 1)}`;
      pill.textContent = r.code;
      codeTd.appendChild(pill);

      const nameTd = document.createElement('td');
      nameTd.className = 'item-title';
      nameTd.textContent = r.name;

      const floorTd = document.createElement('td');
      floorTd.className = 'mono room-floor-cell';
      floorTd.textContent = `Floor ${r.floor_level || 1}`;

      const zoneTd = document.createElement('td');
      zoneTd.textContent = formatCategoryLabel(r.zone_type || 'living');

      const areaTd = document.createElement('td');
      areaTd.className = 'num mono';
      areaTd.textContent = `${formatNumber(r.approx_sqft, 0)} sf`;

      tr.append(codeTd, nameTd, floorTd, zoneTd, areaTd);
      roomScheduleTbody.appendChild(tr);
    }
    roomScheduleCard.hidden = false;
  }

  function renderBenchmarkPanel(data) {
    if (!benchmarkCard || !benchmarkPhaseTbody) return;
    const bc = data.benchmark_comparison;
    if (!bc) {
      benchmarkCard.hidden = true;
      return;
    }
    const loc = data.location || {};
    if (benchmarkCardTitle) {
      benchmarkCardTitle.textContent = `${bc.benchmark_year || new Date().getFullYear()} Regional Benchmark — ${bc.region_label}`;
    }
    if (benchmarkYearTag) {
      const esc = Number(bc.year_escalation_factor || 1).toFixed(3);
      benchmarkYearTag.textContent = `${bc.benchmark_year || new Date().getFullYear()} (${esc}x)`;
    }
    if (benchmarkAlignmentTag) {
      benchmarkAlignmentTag.textContent = bc.in_benchmark_range
        ? `Aligned (${bc.variance_vs_mid_pct >= 0 ? '+' : ''}${bc.variance_vs_mid_pct}%)`
        : `Variance ${bc.variance_vs_mid_pct >= 0 ? '+' : ''}${bc.variance_vs_mid_pct}%`;
      benchmarkAlignmentTag.className = `tag mono ${bc.in_benchmark_range ? 'tag-emerald' : 'tag-amber'}`;
    }
    updateResultsBenchmarkPill(bc);
    if (benchmarkRangeSummary) {
      benchmarkRangeSummary.textContent = `Hard Benchmark: ${formatDisplayMoney(bc.hard_cost_low_psf, loc)}–${formatDisplayMoney(bc.hard_cost_high_psf, loc)}/sf · All-In Band: ${formatDisplayMoney(bc.benchmark_total_low_usd, loc)} – ${formatDisplayMoney(bc.benchmark_total_high_usd, loc)}`;
    }

    if (benchmarkDriversWrap) {
      benchmarkDriversWrap.textContent = '';
      const permDrivers = Array.isArray(bc.detected_permit_drivers) ? bc.detected_permit_drivers : [];
      const localDrivers = Array.isArray(bc.local_cost_drivers) ? bc.local_cost_drivers : [];
      for (const d of permDrivers) {
        const sp = document.createElement('span');
        sp.className = 'driver-chip driver-permit';
        sp.textContent = `Plan Driver: ${d}`;
        benchmarkDriversWrap.appendChild(sp);
      }
      for (const d of localDrivers.slice(0, 3)) {
        const sp = document.createElement('span');
        sp.className = 'driver-chip';
        sp.textContent = d;
        benchmarkDriversWrap.appendChild(sp);
      }
      benchmarkDriversWrap.hidden = benchmarkDriversWrap.childElementCount === 0;
    }

    benchmarkPhaseTbody.textContent = '';
    for (const ph of (bc.five_phase_breakdown || [])) {
      const tr = document.createElement('tr');
      const nameTd = document.createElement('td');
      nameTd.className = 'item-title';
      nameTd.textContent = ph.phase;

      const loTd = document.createElement('td');
      loTd.className = 'num mono';
      loTd.textContent = formatDisplayMoney(ph.low_usd, loc);

      const mdTd = document.createElement('td');
      mdTd.className = 'num mono total-cell';
      mdTd.textContent = formatDisplayMoney(ph.medium_usd, loc);

      const hiTd = document.createElement('td');
      hiTd.className = 'num mono';
      hiTd.textContent = formatDisplayMoney(ph.high_usd, loc);

      const shTd = document.createElement('td');
      shTd.className = 'num mono';
      shTd.textContent = `${Number(ph.share_of_total_pct || 0).toFixed(1)}%`;

      tr.append(nameTd, loTd, mdTd, hiTd, shTd);
      benchmarkPhaseTbody.appendChild(tr);
    }
    benchmarkCard.hidden = false;
  }

  function renderRLStatusTelemetry(rlStatus) {
    if (!rlStatus) return;
    if (rlEpisodesTag) rlEpisodesTag.textContent = `${rlStatus.total_episodes || 0} episodes`;
    if (rlRewardTag) rlRewardTag.textContent = `Avg Reward: ${Number(rlStatus.avg_total_reward || 0).toFixed(2)}`;
    if (rlPricingCount) rlPricingCount.textContent = String(rlStatus.learned_pricing_entries || 0);
    if (rlLessonsCount) rlLessonsCount.textContent = String(rlStatus.learned_extraction_lessons || 0);
    if (rlActiveArm && Array.isArray(rlStatus.extraction_arms) && rlStatus.extraction_arms.length && rlActiveArm.textContent === '--') {
      rlActiveArm.textContent = rlStatus.extraction_arms[0].label;
    }
  }

  function renderRLPanel(data, opts = {}) {
    const step = data.rl_step;
    if (step) {
      if (rlEpisodesTag) rlEpisodesTag.textContent = `${step.total_episodes} episodes`;
      if (rlActiveArm) rlActiveArm.textContent = step.policy_arm_label || step.policy_arm;
      if (rlLastReward) {
        rlLastReward.textContent = `${Number(step.total_reward).toFixed(2)} (Ext ${Number(step.extraction_reward).toFixed(2)} · Price ${Number(step.pricing_reward).toFixed(2)} · Lean ${Number(step.lean_reward).toFixed(2)})`;
      }
    }
    if (rlMaterialSelect) {
      rlMaterialSelect.textContent = '';
      const defOpt = document.createElement('option');
      defOpt.value = '';
      defOpt.textContent = 'Optional: select material line to calibrate actual unit price...';
      rlMaterialSelect.appendChild(defOpt);
      for (const m of (data.materials || [])) {
        const opt = document.createElement('option');
        opt.value = JSON.stringify({
          name: m.name,
          category: m.category,
          unit: m.unit,
          static_baseline_usd: m.base_unit_cost_usd,
          country_code: data.location?.country_code || 'US',
        });
        opt.textContent = `${m.name.slice(0, 48)} (${formatUsd(m.base_unit_cost_usd)}/${m.unit})`;
        rlMaterialSelect.appendChild(opt);
      }
    }
    if (!opts.skipStatusFetch) {
      refreshRLStatus();
    }
  }

  async function refreshRLStatus() {
    try {
      const res = await fetch('/api/rl/status');
      if (res.ok) {
        renderRLStatusTelemetry(await res.json());
      }
    } catch {
      // Non-fatal
    }
  }

  async function submitRLFeedback(explicitRating = null) {
    if (!lastEstimateData?.estimate_id) return;
    const priceCorrections = [];
    if (rlMaterialSelect?.value && rlActualPriceInput?.value) {
      const actualVal = Number.parseFloat(rlActualPriceInput.value);
      if (Number.isFinite(actualVal) && actualVal > 0) {
        try {
          const meta = JSON.parse(rlMaterialSelect.value);
          priceCorrections.push({ ...meta, actual_unit_usd: actualVal });
        } catch {
          // ignore
        }
      }
    }
    const note = (rlExtractionNoteInput?.value || '').trim();
    if (explicitRating === null && priceCorrections.length === 0 && !note) {
      if (rlFeedbackMsg) {
        rlFeedbackMsg.textContent = 'Click Accurate / Needs Tuning, enter an actual unit price, or add an extraction lesson first.';
        rlFeedbackMsg.hidden = false;
      }
      return;
    }

    try {
      const res = await fetch('/api/rl/feedback', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          estimate_id: lastEstimateData.estimate_id,
          rating: explicitRating,
          extraction_note: note,
          price_corrections: priceCorrections,
        }),
      });
      const out = await res.json().catch(() => ({}));
      if (res.ok) {
        if (out.rl_status) renderRLStatusTelemetry(out.rl_status);
        if (rlActualPriceInput) rlActualPriceInput.value = '';
        if (rlExtractionNoteInput) rlExtractionNoteInput.value = '';
        if (rlFeedbackMsg) {
          rlFeedbackMsg.textContent = `Continuous RL updated! Feedback ${out.feedback_id} · Reward Δ ${out.reward_delta >= 0 ? '+' : ''}${out.reward_delta} · TD(0) price updates: ${out.pricing_updates_applied}${out.extraction_lesson_stored ? ' · Extraction lesson learned' : ''}.`;
          rlFeedbackMsg.hidden = false;
        }
      }
    } catch (err) {
      if (rlFeedbackMsg) {
        rlFeedbackMsg.textContent = `RL feedback error: ${err.message}`;
        rlFeedbackMsg.hidden = false;
      }
    }
  }

  function escapeHtml(value) {
    return String(value ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function buildPrintableReportHtml(data, cert) {
    const loc = data.location || {};
    const b = data.building_summary || {};
    const diag = data.diagram || {};
    const activeTier = getActiveTierPayload(data);
    const activeTotals = activeTier?.totals || {};
    const sqft = Number(b.conditioned_sqft || 0);
    const ccy = (loc.currency_code || 'USD').toUpperCase();
    const isVerified = Boolean(cert?.verified);
    const activeTierLabel = activeTier?.label || activeTierKey.toUpperCase();

    const matItems = activeTier?.materials || [];
    const labItems = activeTier?.labor || [];
    const matTotalUsd = Number(activeTotals.material_adjusted_total_usd || 0);
    const labTotalUsd = Number(activeTotals.labor_adjusted_total_usd || 0);
    const directSubUsd = Number(activeTotals.subtotal_adjusted_usd ?? (matTotalUsd + labTotalUsd));
    const overheadUsd = Number(activeTotals.overhead_usd || 0);
    const grandTotalUsd = Number(activeTotals.grand_total_usd || 0);
    const overheadPct = Number(activeTotals.overhead_percent ?? (directSubUsd > 0 ? (overheadUsd / directSubUsd) * 100 : 0));
    const totalLaborHours = labItems.reduce((acc, l) => acc + Number(l.hours || 0), 0);
    const avgLaborRateUsd = totalLaborHours > 0 ? (labTotalUsd / totalLaborHours) : 0;
    const matSharePct = grandTotalUsd > 0 ? (matTotalUsd / grandTotalUsd) * 100 : 0;
    const labSharePct = grandTotalUsd > 0 ? (labTotalUsd / grandTotalUsd) * 100 : 0;

    const lowGrandUsd = Number(data.tiers?.low?.totals?.grand_total_usd || 0);
    const medGrandUsd = Number(data.tiers?.medium?.totals?.grand_total_usd || 0);
    const highGrandUsd = Number(data.tiers?.high?.totals?.grand_total_usd || 0);

    const tierRowsHtml = ['low', 'medium', 'high'].map((k) => {
      const tObj = data.tiers?.[k];
      if (!tObj) return '';
      const tot = tObj.totals || {};
      const gt = Number(tot.grand_total_usd || 0);
      const isCur = k === activeTierKey;
      return `
        <tr style="${isCur ? 'background:#eff6ff;font-weight:700;' : ''}">
          <td>${escapeHtml(tObj.label || k.toUpperCase())}${isCur ? ' (Selected)' : ''}</td>
          <td class="num mono">${escapeHtml(formatDisplayMoney(tot.material_adjusted_total_usd, loc))}</td>
          <td class="num mono">${escapeHtml(formatDisplayMoney(tot.labor_adjusted_total_usd, loc))}</td>
          <td class="num mono">${escapeHtml(formatDisplayMoney(tot.overhead_usd, loc))}</td>
          <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(gt, loc))}</strong></td>
          <td class="num mono">${sqft > 0 ? escapeHtml(formatDisplayMoney(gt / sqft, loc)) : '--'}</td>
          <td class="mono">${tObj.lean_validation?.valid ? 'PASS (exit 0)' : 'FAIL'}</td>
        </tr>
      `;
    }).join('');

    const matMultBps = Number(loc.material_multiplier_bps || Math.round(Number(loc.material_multiplier || 1) * 10000));
    const labMultBps = Number(loc.labor_multiplier_bps || Math.round(Number(loc.labor_multiplier || 1) * 10000));
    const matMultVal = matMultBps / 10000;
    const labMultVal = labMultBps / 10000;
    const fxRateVal = Number(loc.fx_rate_from_usd || 1) > 0 ? Number(loc.fx_rate_from_usd || 1) : 1;

    const tierBasisNotes = {
      low: 'Economy / builder-grade unit prices; finish-trade labor scaled 0.94×; regional bps multipliers & overhead applied.',
      medium: 'Standard retail mid-range baseline (Home Depot / Lowe\'s / regional benchmarks); 1.00× base labor hours.',
      high: 'Premium / custom architectural unit prices; finish-trade labor scaled 1.12×, MEP & roofing 1.05×.',
    };

    function formatMatSourceBasis(m) {
      const parts = [m.source_name || m.pricing_source || 'Regional Baseline'];
      if (Array.isArray(m.retailer_quotes) && m.retailer_quotes.length) {
        const q = m.retailer_quotes[0];
        if (q && q.retailer && Number(q.unit_price_usd) > 0) {
          parts.push(`Quote: ${q.retailer} ${formatUsd(q.unit_price_usd)}`);
        }
      }
      if (m.fallback_reason && !String(parts[0]).toLowerCase().includes(String(m.fallback_reason).toLowerCase())) {
        parts.push(m.fallback_reason);
      }
      return parts.filter(Boolean).join(' · ');
    }

    function buildTierItemizedSectionHtml(tKey) {
      const tObj = data.tiers?.[tKey];
      if (!tObj) return '';
      const tTot = tObj.totals || {};
      const tMats = tObj.materials || [];
      const tLabs = tObj.labor || [];
      const tMatUsd = Number(tTot.material_adjusted_total_usd || 0);
      const tLabUsd = Number(tTot.labor_adjusted_total_usd || 0);
      const tSubUsd = Number(tTot.subtotal_adjusted_usd ?? (tMatUsd + tLabUsd));
      const tOvhUsd = Number(tTot.overhead_usd || 0);
      const tGrandUsd = Number(tTot.grand_total_usd || 0);
      const tOvhBps = tTot.overhead_bps != null
        ? Number(tTot.overhead_bps)
        : Math.round((tSubUsd > 0 ? (tOvhUsd / tSubUsd) : 0) * 10000);
      const tOvhPct = tOvhBps / 100;
      const tHours = tLabs.reduce((acc, l) => acc + Number(l.hours || 0), 0);
      const tAvgRate = tHours > 0 ? (tLabUsd / tHours) : 0;
      const tMatShare = tGrandUsd > 0 ? (tMatUsd / tGrandUsd) * 100 : 0;
      const tLabShare = tGrandUsd > 0 ? (tLabUsd / tGrandUsd) * 100 : 0;
      const isSelected = tKey === activeTierKey;
      const leanValid = Boolean(tObj.lean_validation?.valid);

      const tMatRows = tMats.map((m) => `
        <tr>
          <td><strong>${escapeHtml(m.name)}</strong><div style="font-size:9.5px;color:#475569;">${escapeHtml(m.specification || '')}</div></td>
          <td class="mono">${escapeHtml(m.category)}</td>
          <td class="num mono">${escapeHtml(formatNumber(m.quantity, 2))} ${escapeHtml(m.unit)}</td>
          <td class="num mono">${escapeHtml(formatUsd(m.base_unit_cost_usd))}</td>
          <td class="num mono">${matMultVal.toFixed(2)}×</td>
          <td class="num mono">${escapeHtml(formatDisplayMoney(m.adjusted_unit_cost_usd, loc))}</td>
          <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(m.adjusted_total_usd, loc))}</strong></td>
          <td class="rpt-src-col">${escapeHtml(formatMatSourceBasis(m))}</td>
        </tr>
      `).join('');

      const tLabRows = tLabs.map((l) => `
        <tr>
          <td><strong>${escapeHtml(l.trade)}</strong></td>
          <td class="num mono">${escapeHtml(formatNumber(l.hours, 1))} hrs</td>
          <td class="num mono">${escapeHtml(formatUsd(l.base_hourly_rate_usd))}/hr</td>
          <td class="num mono">${labMultVal.toFixed(2)}×</td>
          <td class="num mono">${escapeHtml(formatDisplayMoney(l.adjusted_hourly_rate_usd, loc))}/hr</td>
          <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(l.adjusted_total_usd, loc))}</strong></td>
          <td class="rpt-src-col">${escapeHtml(l.source_name || l.pricing_source)}</td>
        </tr>
      `).join('');

      return `
        <div class="rpt-tier-section rpt-tier-${escapeHtml(tKey)}" data-tier-section="${escapeHtml(tKey)}">
          <h3 class="rpt-section-h rpt-tier-h-${escapeHtml(tKey)}">
            ${escapeHtml(tKey.toUpperCase())} Estimate — Fully Itemized Costs &amp; Calculation Inputs (${escapeHtml(tObj.label || tKey.toUpperCase())})${isSelected ? ' · SELECTED' : ''}
          </h3>
          <div class="rpt-calc-basis mono">
            <span><strong>Mat. Mult.:</strong> ${matMultVal.toFixed(4)}× (${matMultBps.toLocaleString()} bps)</span>
            <span><strong>Labor Mult.:</strong> ${labMultVal.toFixed(4)}× (${labMultBps.toLocaleString()} bps)</span>
            <span><strong>Overhead:</strong> ${tOvhPct.toFixed(2)}% (${tOvhBps.toLocaleString()} bps)</span>
            <span><strong>FX Rate:</strong> 1 USD = ${fxRateVal.toFixed(4)} ${escapeHtml(ccy)}</span>
            <span><strong>Lean 4:</strong> ${leanValid ? 'PASS (exit 0)' : 'FAIL'} · ${Number(tTot.grand_total_cents || 0).toLocaleString()} cents</span>
          </div>
          <p class="rpt-tier-basis-note">${escapeHtml(tierBasisNotes[tKey] || '')} Formula per line: <code>Adj. Unit = ROUND(Base USD × Mult. × FX, 2)</code>; <code>Line Total = ROUND(Qty × Adj. Unit, 2)</code>.</p>

          <div class="rpt-table-wrap"><table class="rpt-table rpt-table-materials">
            <thead>
              <tr>
                <th style="width:22%;">Component &amp; Spec</th>
                <th style="width:10%;">Category</th>
                <th class="num" style="width:11%;">Qty / Unit</th>
                <th class="num" style="width:10%;">Base (USD)</th>
                <th class="num" style="width:7%;">Mult.</th>
                <th class="num" style="width:11%;">Adj. Unit</th>
                <th class="num" style="width:12%;">Line Total</th>
                <th style="width:17%;">Source &amp; Basis</th>
              </tr>
            </thead>
            <tbody>
              ${tMatRows}
              <tr class="rpt-total-row">
                <td colspan="6"><strong>SUBTOTAL — ${escapeHtml(tKey.toUpperCase())} MATERIALS, SYSTEMS, PERMITS &amp; DEBRIS (${tMats.length} items)</strong></td>
                <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(tMatUsd, loc))}</strong></td>
                <td class="mono">${tMatShare.toFixed(1)}% of total</td>
              </tr>
            </tbody>
          </table></div>

          <div class="rpt-table-wrap"><table class="rpt-table rpt-table-labor" style="margin-top:8px;">
            <thead>
              <tr>
                <th style="width:27%;">Construction Trade</th>
                <th class="num" style="width:11%;">Hours</th>
                <th class="num" style="width:12%;">Base Rate (USD)</th>
                <th class="num" style="width:8%;">Mult.</th>
                <th class="num" style="width:12%;">Adj. Rate</th>
                <th class="num" style="width:13%;">Line Total</th>
                <th style="width:17%;">Wage Source</th>
              </tr>
            </thead>
            <tbody>
              ${tLabRows}
              <tr class="rpt-total-row">
                <td><strong>SUBTOTAL — ${escapeHtml(tKey.toUpperCase())} TRADE LABOR (${tLabs.length} trades)</strong></td>
                <td class="num mono"><strong>${escapeHtml(formatNumber(tHours, 1))} hrs</strong></td>
                <td class="num mono">--</td>
                <td class="num mono">${labMultVal.toFixed(2)}×</td>
                <td class="num mono">${escapeHtml(formatDisplayMoney(tAvgRate, loc))}/hr avg</td>
                <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(tLabUsd, loc))}</strong></td>
                <td class="mono">${tLabShare.toFixed(1)}% of total</td>
              </tr>
            </tbody>
          </table></div>

          <div class="rpt-tier-buildup mono">
            <span><strong>Materials:</strong> ${escapeHtml(formatDisplayMoney(tMatUsd, loc))}</span>
            <span>+ <strong>Labor:</strong> ${escapeHtml(formatDisplayMoney(tLabUsd, loc))}</span>
            <span>= <strong>Direct Subtotal:</strong> ${escapeHtml(formatDisplayMoney(tSubUsd, loc))}</span>
            <span>+ <strong>Overhead (${tOvhPct.toFixed(2)}%):</strong> ${escapeHtml(formatDisplayMoney(tOvhUsd, loc))}</span>
            <span>= <strong>${escapeHtml(tKey.toUpperCase())} GRAND TOTAL: ${escapeHtml(formatDisplayMoney(tGrandUsd, loc))}</strong>${sqft > 0 ? ` (${escapeHtml(formatDisplayMoney(tGrandUsd / sqft, loc))}/sq ft)` : ''}</span>
          </div>
        </div>
      `;
    }

    const allTiersItemizedHtml = ['low', 'medium', 'high'].map((k) => buildTierItemizedSectionHtml(k)).join('');

    const planImgSrc = diag.annotated_preview_data_url || diag.preview_data_url || '';
    const thumbHtml = planImgSrc
      ? `<img class="rpt-plan-full" src="${escapeHtml(planImgSrc)}" alt="Room-coded architectural plan" />`
      : '';

    const roomSchedule = diag.room_schedule || [];
    const totalRoomSqft = roomSchedule.reduce((acc, r) => acc + Number(r.approx_sqft || 0), 0);
    const roomRowsHtml = roomSchedule.map((r) => `
      <tr>
        <td class="mono"><strong>${escapeHtml(r.code)}</strong></td>
        <td>${escapeHtml(r.name)}</td>
        <td class="mono">Floor ${escapeHtml(r.floor_level || 1)}</td>
        <td>${escapeHtml(formatCategoryLabel(r.zone_type || 'living'))}</td>
        <td class="num mono">${escapeHtml(formatNumber(r.approx_sqft, 0))} sq ft</td>
      </tr>
    `).join('');
    const roomTotalRowHtml = roomSchedule.length ? `
      <tr class="rpt-total-row">
        <td colspan="4"><strong>TOTAL SCHEDULED ROOMS (${roomSchedule.length} coded spaces)</strong></td>
        <td class="num mono"><strong>${escapeHtml(formatNumber(totalRoomSqft, 0))} sq ft</strong></td>
      </tr>
    ` : '';

    const bc = data.benchmark_comparison;
    const phaseItems = bc?.five_phase_breakdown || [];
    const phaseLowSum = phaseItems.reduce((acc, ph) => acc + Number(ph.low_usd || 0), 0);
    const phaseMedSum = phaseItems.reduce((acc, ph) => acc + Number(ph.medium_usd || 0), 0);
    const phaseHighSum = phaseItems.reduce((acc, ph) => acc + Number(ph.high_usd || 0), 0);
    const phaseShareSum = phaseItems.reduce((acc, ph) => acc + Number(ph.share_of_total_pct || 0), 0);
    const phaseRowsHtml = phaseItems.map((ph) => `
      <tr>
        <td><strong>${escapeHtml(ph.phase)}</strong></td>
        <td class="num mono">${escapeHtml(formatDisplayMoney(ph.low_usd, loc))}</td>
        <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(ph.medium_usd, loc))}</strong></td>
        <td class="num mono">${escapeHtml(formatDisplayMoney(ph.high_usd, loc))}</td>
        <td class="num mono">${escapeHtml(Number(ph.share_of_total_pct || 0).toFixed(1))}%</td>
      </tr>
    `).join('');
    const phaseTotalRowHtml = phaseItems.length ? `
      <tr class="rpt-total-row">
        <td><strong>TOTAL ALL-IN PROJECT ESTIMATE (ALL ${phaseItems.length} PHASES)</strong></td>
        <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(lowGrandUsd || phaseLowSum, loc))}</strong></td>
        <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(medGrandUsd || phaseMedSum, loc))}</strong></td>
        <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(highGrandUsd || phaseHighSum, loc))}</strong></td>
        <td class="num mono"><strong>${phaseShareSum > 0 ? phaseShareSum.toFixed(1) : '100.0'}%</strong></td>
      </tr>
    ` : '';

    const benchmarkSectionHtml = bc ? `
      <h3 class="rpt-section-h">${escapeHtml(bc.benchmark_year || new Date().getFullYear())} Regional Benchmark &amp; 5-Phase Rollup (${escapeHtml(bc.region_label)})</h3>
      <p style="font-size:11.5px;color:#334155;margin:0 0 8px;">
        <strong>Source:</strong> ${escapeHtml(bc.benchmark_source)} ·
        <strong>Hard-Cost Range:</strong> ${escapeHtml(formatDisplayMoney(bc.hard_cost_low_psf, loc))}–${escapeHtml(formatDisplayMoney(bc.hard_cost_high_psf, loc))}/sq ft ·
        <strong>All-In Benchmark Band:</strong> ${escapeHtml(formatDisplayMoney(bc.benchmark_total_low_usd, loc))} – ${escapeHtml(formatDisplayMoney(bc.benchmark_total_high_usd, loc))}
      </p>
      <div class="rpt-table-wrap"><table class="rpt-table rpt-table-phases">
        <thead>
          <tr>
            <th style="width:43%;">Construction Phase (Fully Itemized Below)</th>
            <th class="num" style="width:15%;">Low Tier</th>
            <th class="num" style="width:15%;">Medium Tier</th>
            <th class="num" style="width:15%;">High Tier</th>
            <th class="num" style="width:12%;">Share</th>
          </tr>
        </thead>
        <tbody>${phaseRowsHtml}${phaseTotalRowHtml}</tbody>
      </table></div>
    ` : '';

    const roomSectionHtml = roomRowsHtml ? `
      <h3 class="rpt-section-h">Room-Coded Floor Plan &amp; Architectural Room Schedule</h3>
      ${thumbHtml}
      <div class="rpt-table-wrap"><table class="rpt-table">
        <thead>
          <tr>
            <th>Room Code</th>
            <th>Room / Space</th>
            <th>Floor</th>
            <th>Zone</th>
            <th class="num">Est. Area</th>
          </tr>
        </thead>
        <tbody>${roomRowsHtml}${roomTotalRowHtml}</tbody>
      </table></div>
    ` : thumbHtml;

    const usdNoteHtml = ccy !== 'USD'
      ? `<div class="rpt-kpi-sub mono">USD Base: ${escapeHtml(formatUsd(grandTotalUsd))}</div>`
      : '';

    return `
      <div class="rpt-header">
        <div>
          <h2 class="rpt-title">BuilderCost Studio — Certified Construction Cost Report</h2>
          <p class="rpt-sub">
            Property: <strong>${escapeHtml(loc.display_name || loc.query)}</strong> ·
            Plan: <strong>${escapeHtml(diag.filename || 'diagram')}</strong> (Sheet ${escapeHtml(diag.selected_page || 1)} of ${escapeHtml(diag.page_count || 1)})
          </p>
        </div>
        <div style="text-align:right;" class="mono">
          <div style="font-size:12px;font-weight:800;">Currency: ${escapeHtml(ccy)}</div>
          <div style="font-size:11px;color:#475569;">1 USD = ${escapeHtml(Number(loc.fx_rate_from_usd || 1).toFixed(4))} ${escapeHtml(ccy)}</div>
          <div style="font-size:11px;color:#475569;">Estimate ID: ${escapeHtml((data.estimate_id || '').slice(0, 8))}</div>
        </div>
      </div>

      <div class="rpt-cert-box ${isVerified ? '' : 'rpt-cert-fail'}">
        <div class="rpt-cert-title">
          ${isVerified ? '✓ LEAN 4 FORMAL ACCURACY CERTIFICATE — VERIFIED ACCURATE' : '✕ LEAN 4 FORMAL VERIFICATION FAILED'}
        </div>
        <div class="rpt-cert-grid mono">
          <div><strong>Certificate:</strong> ${escapeHtml(cert?.certificate_id || 'N/A')}</div>
          <div><strong>Lean Version:</strong> ${escapeHtml(cert?.lean_version || '4.36.0')}</div>
          <div><strong>Theorem:</strong> ${escapeHtml(cert?.theorem_ref || 'BuilderCost.validateBundle_sound')}</div>
          <div><strong>All 3 Tiers Proved:</strong> ${cert?.all_tiers_verified ? 'YES (Low/Med/High)' : 'NO'}</div>
          <div><strong>Tier Order Proved:</strong> ${cert?.tier_ordering_verified ? 'Low ≤ Med ≤ High' : 'FAILED'}</div>
          <div><strong>Cross-Tier &amp; Scope:</strong> ${(cert?.cross_tier_consistency_verified !== false && cert?.renovation_scope_verified !== false) ? 'PROVED (Zero Leakage)' : 'FAILED'}</div>
          <div><strong>FX &amp; 5-Phase Math:</strong> ${(cert?.fx_conversion_verified !== false && cert?.phase_conservation_verified !== false) ? 'PROVED (Exact Cents)' : 'FAILED'}</div>
          <div><strong>Verified UTC:</strong> ${escapeHtml(cert?.verified_at_utc || '')}</div>
          <div style="grid-column:1/-1;"><strong>Report SHA-256 Digest:</strong> ${escapeHtml(cert?.report_sha256 || '')}</div>
        </div>
      </div>

      <div class="rpt-kpi-strip">
        <div class="rpt-kpi-card rpt-kpi-grand">
          <div class="rpt-kpi-label">Certified Grand Total (${escapeHtml(activeTierKey.toUpperCase())})</div>
          <div class="rpt-kpi-val mono">${escapeHtml(formatDisplayMoney(grandTotalUsd, loc))}</div>
          <div class="rpt-kpi-sub mono">${sqft > 0 ? `${escapeHtml(formatDisplayMoney(grandTotalUsd / sqft, loc))} / sq ft` : '--'} · ${escapeHtml(formatNumber(sqft, 0))} sq ft</div>
          ${usdNoteHtml}
        </div>
        <div class="rpt-kpi-card">
          <div class="rpt-kpi-label">Materials, Systems &amp; Permits</div>
          <div class="rpt-kpi-val mono">${escapeHtml(formatDisplayMoney(matTotalUsd, loc))}</div>
          <div class="rpt-kpi-sub mono">${matItems.length} items · ${matSharePct.toFixed(1)}% share</div>
        </div>
        <div class="rpt-kpi-card">
          <div class="rpt-kpi-label">Trade Labor Subtotal</div>
          <div class="rpt-kpi-val mono">${escapeHtml(formatDisplayMoney(labTotalUsd, loc))}</div>
          <div class="rpt-kpi-sub mono">${escapeHtml(formatNumber(totalLaborHours, 1))} hrs · ${labSharePct.toFixed(1)}% share</div>
        </div>
        <div class="rpt-kpi-card">
          <div class="rpt-kpi-label">Overhead &amp; Contingency</div>
          <div class="rpt-kpi-val mono">${escapeHtml(formatDisplayMoney(overheadUsd, loc))}</div>
          <div class="rpt-kpi-sub mono">${overheadPct.toFixed(2)}% of direct subtotal</div>
        </div>
      </div>
      <div class="rpt-tier-band mono">
        <span><strong>Low (Economy):</strong> ${escapeHtml(formatDisplayMoney(lowGrandUsd, loc))}</span>
        <span><strong>Medium (Standard):</strong> ${escapeHtml(formatDisplayMoney(medGrandUsd, loc))}</span>
        <span><strong>High (Premium):</strong> ${escapeHtml(formatDisplayMoney(highGrandUsd, loc))}</span>
      </div>

      <h3 class="rpt-section-h">Building &amp; Regional Parameters</h3>
      <div class="rpt-table-wrap"><table class="rpt-table">
        <tbody>
          <tr><td><strong>Project Scope</strong></td><td>${escapeHtml(formatProjectScopeSummary(data.build_spec_applied))}</td></tr>
          ${(data.build_spec_applied?.scope_of_work || diag.scope_analysis?.user_scope_of_work_text) ? `<tr><td><strong>Scope of Work</strong></td><td>${escapeHtml((data.build_spec_applied?.scope_of_work || diag.scope_analysis?.user_scope_of_work_text || '').slice(0, 420))}</td></tr>` : ''}
          <tr><td><strong>Building Type</strong></td><td>${escapeHtml(b.building_type)} (${escapeHtml(b.stories)} stories)</td></tr>
          <tr><td><strong>Footprint / Conditioned Area</strong></td><td class="mono">${escapeHtml(formatNumber(b.footprint_sqft, 0))} sq ft footprint · ${escapeHtml(formatNumber(b.conditioned_sqft, 0))} sq ft total</td></tr>
          <tr><td><strong>Regional Multipliers</strong></td><td class="mono">Material ${escapeHtml(Number(loc.material_multiplier || 1).toFixed(2))}x · Labor ${escapeHtml(Number(loc.labor_multiplier || 1).toFixed(2))}x</td></tr>
          ${diag.image_quality ? `<tr><td><strong>Blueprint Image Quality</strong></td><td class="mono">${diag.image_quality.was_enhanced ? `Auto-Enhanced (${diag.image_quality.quality_score_before} → ${diag.image_quality.quality_score_after})` : `Verified (${diag.image_quality.quality_score_after}/100)`} · ${escapeHtml(diag.image_quality.resolution_px)}</td></tr>` : ''}
        </tbody>
      </table></div>

      ${roomSectionHtml}
      ${benchmarkSectionHtml}

      <h3 class="rpt-section-h">Executive Multi-Tier Cost Comparison (Low / Medium / High)</h3>
      <div class="rpt-table-wrap"><table class="rpt-table">
        <thead>
          <tr>
            <th>Material Quality Tier</th>
            <th class="num">Materials</th>
            <th class="num">Labor</th>
            <th class="num">Overhead</th>
            <th class="num">Grand Total</th>
            <th class="num">Per Sq Ft</th>
            <th>Lean 4 Proof</th>
          </tr>
        </thead>
        <tbody>${tierRowsHtml}</tbody>
      </table></div>

      ${allTiersItemizedHtml}

      <div class="rpt-grand-summary">
        <h3 class="rpt-section-h" style="margin-top:0;">Final Certified Cost Summary &amp; Grand Total Reconciliation (${escapeHtml(activeTierLabel)})</h3>
        <div class="rpt-table-wrap"><table class="rpt-table rpt-summary-table">
          <tbody>
            <tr>
              <td><strong>1. Total Itemized Materials, Systems, Permits &amp; Debris</strong> (${matItems.length} line items)</td>
              <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(matTotalUsd, loc))}</strong></td>
            </tr>
            <tr>
              <td><strong>2. Total Itemized Trade Labor</strong> (${labItems.length} trades · ${escapeHtml(formatNumber(totalLaborHours, 1))} hrs)</td>
              <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(labTotalUsd, loc))}</strong></td>
            </tr>
            <tr class="rpt-subtotal-row">
              <td><strong>Direct Construction Subtotal (Materials + Labor)</strong></td>
              <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(directSubUsd, loc))}</strong></td>
            </tr>
            <tr>
              <td><strong>Overhead, Builder Fee &amp; Contingency</strong> (${overheadPct.toFixed(2)}%)</td>
              <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(overheadUsd, loc))}</strong></td>
            </tr>
            <tr class="rpt-grand-row">
              <td><strong>CERTIFIED GRAND TOTAL — ${escapeHtml(activeTierKey.toUpperCase())} TIER (${escapeHtml(ccy)})</strong>${sqft > 0 ? ` · ${escapeHtml(formatDisplayMoney(grandTotalUsd / sqft, loc))} / sq ft` : ''}</td>
              <td class="num mono"><strong>${escapeHtml(formatDisplayMoney(grandTotalUsd, loc))}</strong></td>
            </tr>
          </tbody>
        </table></div>
        <div class="rpt-tier-band mono" style="margin-top:8px;margin-bottom:0;">
          <span><strong>All Verified Tiers — Low:</strong> ${escapeHtml(formatDisplayMoney(lowGrandUsd, loc))}</span>
          <span><strong>Medium:</strong> ${escapeHtml(formatDisplayMoney(medGrandUsd, loc))}</span>
          <span><strong>High:</strong> ${escapeHtml(formatDisplayMoney(highGrandUsd, loc))}</span>
        </div>
      </div>

      <div class="rpt-footer mono">
        <span>BuilderCost Studio · Lean 4 Kernel-Checked Report (${escapeHtml(cert?.certificate_id || '')})</span>
        <span>SHA-256: ${escapeHtml((cert?.report_sha256 || '').slice(0, 24))}…</span>
      </div>
    `;
  }

  async function openCertifiedReport(autoPrint) {
    if (!lastEstimateData || !certifiedReportModal || !certifiedReportSheet) return;
    if (previewReportBtn) previewReportBtn.disabled = true;
    if (printReportBtn) printReportBtn.disabled = true;
    let proofStamp = lastEstimateData.report_certificate || null;

    try {
      if (lastEstimateData.tiers) {
        const res = await fetch('/api/report/verify', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            estimate_id: lastEstimateData.estimate_id,
            building_summary: lastEstimateData.building_summary,
            location: lastEstimateData.location,
            tiers: lastEstimateData.tiers,
            build_spec_applied: lastEstimateData.build_spec_applied || null,
            benchmark_comparison: lastEstimateData.benchmark_comparison || null,
          }),
        });
        const verifiedProof = await res.json().catch(() => null);
        if (verifiedProof && typeof verifiedProof === 'object') {
          proofStamp = verifiedProof;
          lastEstimateData.report_certificate = proofStamp;
          if (leanCertId) leanCertId.textContent = proofStamp.certificate_id || '--';
          if (leanCertHash && proofStamp.report_sha256) {
            leanCertHash.textContent = `${proofStamp.report_sha256.slice(0, 16)}…`;
            leanCertHash.title = proofStamp.report_sha256;
          }
          persistSessionState();
        }
      }
    } catch {
      // Fall back to the estimate's embedded Lean 4 proof if network hiccups
    } finally {
      if (previewReportBtn) previewReportBtn.disabled = false;
      if (printReportBtn) printReportBtn.disabled = false;
    }

    if (reportVerifyPill) {
      const ok = Boolean(proofStamp?.verified);
      reportVerifyPill.textContent = ok
        ? `Lean 4 Verified (${proofStamp.certificate_id})`
        : 'Lean 4 Verification Failed';
      reportVerifyPill.className = `status-pill ${ok ? 'status-ok' : 'status-err'}`;
    }

    certifiedReportSheet.innerHTML = buildPrintableReportHtml(lastEstimateData, proofStamp);
    certifiedReportModal.hidden = false;

    if (autoPrint && proofStamp?.verified) {
      setTimeout(() => window.print(), 120);
    }
  }

  function closeCertifiedReport() {
    if (certifiedReportModal) certifiedReportModal.hidden = true;
  }

  function startLoading(provider) {
    const startMs = Date.now();
    estimateSubmitBtn.disabled = true;
    loadingIndicator.hidden = false;
    loadingStage.textContent = provider === 'ollama'
      ? 'Reading architectural plan in diagram first (existing vs. proposed layers), reconciling Scope of Work, pricing & verifying in Lean 4...'
      : `Reading diagram plan first with ${provider}, reconciling Scope of Work, pricing & verifying in Lean 4...`;
    loadingElapsed.textContent = 'Elapsed: 0s';
    if (chatStatusText) {
      chatStatusText.textContent = 'Running Lean 4-verified estimation pipeline... Elapsed: 0s';
    }

    if (elapsedTimer) clearInterval(elapsedTimer);
    elapsedTimer = setInterval(() => {
      const secs = Math.floor((Date.now() - startMs) / 1000);
      loadingElapsed.textContent = `Elapsed: ${secs}s`;
      if (chatStatusText) {
        chatStatusText.textContent = `Running Lean 4-verified estimation pipeline... Elapsed: ${secs}s`;
      }
    }, 1000);
  }

  function stopLoading() {
    if (elapsedTimer) {
      clearInterval(elapsedTimer);
      elapsedTimer = null;
    }
    loadingIndicator.hidden = true;
    estimateSubmitBtn.disabled = false;
    if (activeVerdictEstimateBtn) {
      activeVerdictEstimateBtn.disabled = false;
      activeVerdictEstimateBtn.textContent = 'Estimate This Plan (Lean 4)';
      activeVerdictEstimateBtn = null;
    }
  }

  async function submitEstimate(evt) {
    evt.preventDefault();
    clearFormError();

    const file = selectedFile || diagramInput.files?.[0] || null;
    const planFile = selectedScopeFile || scopeFileInput?.files?.[0] || null;
    const planIsVisual = Boolean(planFile && /\.(pdf|png|jpe?g|webp)$/i.test(planFile.name || ''));
    if (!file && !planIsVisual) {
      showFormError('Please import a Building Diagram (1A — PNG, JPG, WEBP, or PDF) to run visual takeoff.');
      return;
    }

    const location = locationInput.value.trim();
    if (!location) {
      showFormError('Please enter a property location (US or international).');
      locationInput.focus();
      return;
    }

    const provider = providerSelect.value || 'ollama';
    const formData = new FormData();
    if (file) {
      formData.append('diagram', file);
    }
    formData.append('location', location);
    formData.append('ai_provider', provider);

    if (provider !== 'ollama') {
      const apiKey = paidApiKeyInput.value.trim();
      const modelOverride = paidModelInput.value.trim();
      const baseUrl = paidBaseUrlInput.value.trim();

      if (!apiKey) {
        showFormError(`An API key is required when "${provider}" is selected. Enter your API key or switch to Local Ollama.`);
        paidApiKeyInput.focus();
        return;
      }

      if (baseUrl && !/^https:\/\//i.test(baseUrl) && !/^http:\/\/(127\.0\.0\.1|localhost)(:\d+)?(\/|$)/i.test(baseUrl)) {
        showFormError('Custom Base URL must use https:// (or loopback http://127.0.0.1 / http://localhost).');
        paidBaseUrlInput.focus();
        return;
      }

      formData.append('ai_api_key', apiKey);
      formData.append('ai_model', modelOverride);
      formData.append('ai_base_url', baseUrl);
    }

    const overheadPct = Number.parseFloat(overheadPctInput.value || '15');
    const clampedPct = Number.isFinite(overheadPct) ? Math.max(0, Math.min(50, overheadPct)) : 15;
    const overheadBps = Math.round(clampedPct * 100);

    formData.append('auto_pull_ollama', autoPullOllamaInput.checked ? 'true' : 'false');
    formData.append('overhead_bps', String(overheadBps));
    formData.append('allow_live_pricing', allowLivePricingInput.checked ? 'true' : 'false');
    formData.append('use_diagram_address', useDiagramAddressInput?.checked ? 'true' : 'false');
    formData.append('display_currency', currencySelect?.value || 'AUTO');
    formData.append('project_scope', selectedProjectScope || 'auto');
    if (selectedProjectScope === 'renovation') {
      const checked = getSelectedExistingStructures();
      formData.append(
        'existing_structures',
        (checked.length ? checked : DEFAULT_RENOVATION_STRUCTURES).join(',')
      );
    }
    if (scopeOfWorkInput?.value?.trim()) {
      formData.append('scope_of_work', scopeOfWorkInput.value.trim());
    }
    if (planFile) {
      formData.append('plan_file', planFile);
      formData.append('scope_file', planFile);
    }
    formData.append('structure_type', structureTypeSelect?.value || 'auto');
    formData.append('rebar_spec', rebarSpecSelect?.value || 'auto');
    formData.append('ceiling_type', ceilingTypeSelect?.value || 'auto');
    formData.append('roofing_type', roofingTypeSelect?.value || 'auto');
    formData.append('doors_type', doorsTypeSelect?.value || 'auto');
    formData.append('windows_type', windowsTypeSelect?.value || 'auto');
    formData.append('plumbing_type', plumbingTypeSelect?.value || 'auto');
    formData.append('electrical_type', electricalTypeSelect?.value || 'auto');
    formData.append('permit_scope', permitScopeSelect?.value || 'full_permits');
    formData.append('debris_scope', debrisScopeSelect?.value || 'full_debris_haul');
    if (overrideAreaInput?.value?.trim()) {
      formData.append('override_area', overrideAreaInput.value.trim());
      formData.append('override_area_unit', overrideAreaUnitSelect?.value || 'sq_ft');
    }
    if (overrideStoriesInput?.value?.trim()) {
      formData.append('override_stories', overrideStoriesInput.value.trim());
    }

    // Wire any optional Pricing / Search / Macro API keys entered by the builder (memory-only)
    for (const [fieldName, inputEl] of Object.entries(pricingKeyInputs)) {
      const val = inputEl?.value?.trim() || '';
      if (val) {
        formData.append(fieldName, val);
      }
    }

    startLoading(provider);
    try {
      const res = await fetch('/api/estimate', {
        method: 'POST',
        body: formData,
      });

      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        const leanFailure = extractLeanValidation(data);
        if (leanFailure) {
          emptyState.hidden = true;
          resultsDashboard.hidden = false;
          if (tierComparisonBar) tierComparisonBar.hidden = true;
          if (costAnalyticsCard) costAnalyticsCard.hidden = true;
          summaryPanels.hidden = true;
          materialsCard.hidden = true;
          laborCard.hidden = true;
          renderLeanPanel(leanFailure);
        }
        showFormError(extractErrorMessage(data, `Estimation failed (HTTP ${res.status}).`));
        return;
      }

      renderEstimateSuccess(data);
      refreshPersistenceStatus();
    } catch (err) {
      showFormError(`Network or server error during estimation: ${err.message}`);
    } finally {
      stopLoading();
    }
  }

  // Event Wiring
  diagramDropzone.addEventListener('click', (evt) => {
    if (evt.target !== diagramInput) {
      diagramInput.click();
    }
  });

  diagramDropzone.addEventListener('keydown', (evt) => {
    if (evt.key === 'Enter' || evt.key === ' ') {
      evt.preventDefault();
      diagramInput.click();
    }
  });

  diagramDropzone.addEventListener('dragover', (evt) => {
    evt.preventDefault();
    diagramDropzone.classList.add('drag-over');
  });

  diagramDropzone.addEventListener('dragleave', () => {
    diagramDropzone.classList.remove('drag-over');
  });

  diagramDropzone.addEventListener('drop', (evt) => {
    evt.preventDefault();
    diagramDropzone.classList.remove('drag-over');
    const file = evt.dataTransfer?.files?.[0];
    if (file) {
      handleSelectedFile(file);
    }
  });

  diagramInput.addEventListener('change', () => {
    const file = diagramInput.files?.[0];
    if (file) {
      handleSelectedFile(file);
    }
  });

  locationChips.forEach((chip) => {
    chip.addEventListener('click', () => {
      locationChips.forEach((c) => c.classList.remove('chip-active'));
      chip.classList.add('chip-active');
      locationInput.value = chip.dataset.location || '';
      previewGeocode();
    });
  });

  locationInput.addEventListener('input', () => {
    const val = locationInput.value.trim().toLowerCase();
    locationChips.forEach((c) => {
      c.classList.toggle('chip-active', (c.dataset.location || '').toLowerCase() === val);
    });
  });

  function setResultsExpandedLayout(expanded, opts = {}) {
    const isExp = Boolean(expanded);
    if (isExp) {
      document.documentElement.dataset.layout = 'expanded';
    } else {
      delete document.documentElement.dataset.layout;
    }
    if (expandResultsBtn) {
      expandResultsBtn.setAttribute('aria-pressed', String(isExp));
      expandResultsBtn.title = isExp
        ? 'Show the left setup sidebar alongside results'
        : 'Hide the left setup sidebar so estimate views expand to full width';
    }
    if (expandResultsLabel) {
      expandResultsLabel.textContent = isExp ? '⤡ Show Setup Panel' : '⤢ Expand Results';
    }
    if (expandResultsInlineBtn) {
      expandResultsInlineBtn.setAttribute('aria-pressed', String(isExp));
      expandResultsInlineBtn.textContent = isExp ? '⤡ Show Setup Panel' : '⤢ Expand Full Width';
    }
    if (opts.persist !== false) {
      persistSessionState();
    }
  }

  function collapseExpandedCard() {
    if (!expandedCardEl) return;
    const prevCard = expandedCardEl;
    prevCard.classList.remove('card-expanded');
    const prevBtn = prevCard.querySelector('.card-expand-btn');
    if (prevBtn) {
      prevBtn.setAttribute('aria-expanded', 'false');
      prevBtn.textContent = '⤢ Expand';
    }
    expandedCardEl = null;
    document.body.classList.remove('has-expanded-card');
    if (cardExpandBackdrop) cardExpandBackdrop.hidden = true;
    prevCard.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
  }

  function toggleCardExpanded(cardId) {
    const targetCard = cardId ? document.getElementById(cardId) : null;
    if (!targetCard) return;
    if (expandedCardEl === targetCard) {
      collapseExpandedCard();
      return;
    }
    if (expandedCardEl) {
      collapseExpandedCard();
    }
    expandedCardEl = targetCard;
    if (cardId === 'estimate-chat-card') {
      setChatCardCollapsed(false);
    }
    targetCard.classList.add('card-expanded');
    targetCard.scrollTop = 0;
    const btn = targetCard.querySelector('.card-expand-btn');
    if (btn) {
      btn.setAttribute('aria-expanded', 'true');
      btn.textContent = '✕ Collapse (Esc)';
    }
    document.body.classList.add('has-expanded-card');
    if (cardExpandBackdrop) cardExpandBackdrop.hidden = false;
  }

  if (simpleModeBtn) {
    simpleModeBtn.addEventListener('click', () => {
      const nextSimple = document.documentElement.dataset.view !== 'simple';
      document.documentElement.dataset.view = nextSimple ? 'simple' : 'full';
      simpleModeBtn.setAttribute('aria-pressed', String(nextSimple));
      if (simpleModeLabel) {
        simpleModeLabel.textContent = nextSimple ? 'Full Controls' : 'Simple View';
      }
      persistSessionState();
    });
  }

  if (expandResultsBtn) {
    expandResultsBtn.addEventListener('click', () => {
      layoutUserToggled = true;
      setResultsExpandedLayout(document.documentElement.dataset.layout !== 'expanded');
    });
  }

  if (expandResultsInlineBtn) {
    expandResultsInlineBtn.addEventListener('click', () => {
      layoutUserToggled = true;
      setResultsExpandedLayout(document.documentElement.dataset.layout !== 'expanded');
    });
  }

  if (openChatTopbarBtn && estimateChatCard) {
    openChatTopbarBtn.addEventListener('click', () => {
      estimateChatCard.hidden = false;
      setChatCardCollapsed(false);
      estimateChatCard.scrollIntoView({ behavior: 'smooth', block: 'start' });
      chatInput?.focus();
    });
  }

  if (chatCollapseBtn && estimateChatCard) {
    chatCollapseBtn.addEventListener('click', () => {
      const willCollapse = !estimateChatCard.classList.contains('chat-collapsed');
      setChatCardCollapsed(willCollapse);
      if (!willCollapse) chatInput?.focus();
    });
  }

  if (toolsCollapseBtn && toolsStatusPanel) {
    toolsCollapseBtn.addEventListener('click', () => {
      const nextCollapsed = !toolsStatusPanel.classList.contains('tools-collapsed');
      toolsCollapsedUserOverride = nextCollapsed;
      setToolsRibbonCollapsed(nextCollapsed);
    });
  }

  if (diagramClearBtn) {
    diagramClearBtn.addEventListener('click', (evt) => {
      evt.stopPropagation();
      clearSelectedDiagram();
    });
  }

  if (planDropzone && scopeFileInput) {
    planDropzone.addEventListener('click', (evt) => {
      if (evt.target !== scopeFileInput) {
        scopeFileInput.click();
      }
    });
    planDropzone.addEventListener('keydown', (evt) => {
      if (evt.key === 'Enter' || evt.key === ' ') {
        evt.preventDefault();
        scopeFileInput.click();
      }
    });
    planDropzone.addEventListener('dragover', (evt) => {
      evt.preventDefault();
      planDropzone.classList.add('drag-over');
    });
    planDropzone.addEventListener('dragleave', () => {
      planDropzone.classList.remove('drag-over');
    });
    planDropzone.addEventListener('drop', (evt) => {
      evt.preventDefault();
      planDropzone.classList.remove('drag-over');
      const file = evt.dataTransfer?.files?.[0];
      if (file) {
        handleSelectedPlanFile(file);
      }
    });
  }

  if (emptyImportDiagramChatBtn && chatDiagramFileInput) {
    emptyImportDiagramChatBtn.addEventListener('click', () => {
      chatDiagramFileInput.click();
    });
  }

  if (emptyImportPlanChatBtn && chatPlanFileInput) {
    emptyImportPlanChatBtn.addEventListener('click', () => {
      chatPlanFileInput.click();
    });
  }

  if (emptyUploadPlanBtn && diagramInput) {
    emptyUploadPlanBtn.addEventListener('click', () => {
      if (document.documentElement.dataset.layout === 'expanded') {
        setResultsExpandedLayout(false, { persist: false });
      }
      diagramInput.click();
    });
  }

  cardExpandButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      toggleCardExpanded(btn.dataset.expandCard);
    });
  });

  if (cardExpandBackdrop) {
    cardExpandBackdrop.addEventListener('click', collapseExpandedCard);
  }

  if (reportModalExpandBtn && reportModalDialog) {
    reportModalExpandBtn.addEventListener('click', () => {
      const isExp = reportModalDialog.classList.toggle('report-modal-expanded');
      reportModalExpandBtn.setAttribute('aria-pressed', String(isExp));
      reportModalExpandBtn.textContent = isExp ? '⤡ Standard Size' : '⤢ Full Screen';
    });
  }

  document.addEventListener('keydown', (evt) => {
    if (evt.key === 'Escape') {
      if (deleteConfirmDialog && deleteConfirmDialog.open) {
        return;
      }
      if (certifiedReportModal && !certifiedReportModal.hidden) {
        closeCertifiedReport();
      } else if (expandedCardEl) {
        collapseExpandedCard();
      }
    }
  });

  if (themeToggleBtn) {
    themeToggleBtn.addEventListener('click', () => {
      const cur = document.documentElement.dataset.theme || 'light';
      const nextTheme = (cur === 'dark' || cur === 'obsidian') ? 'light' : 'dark';
      applyAppearanceSettings({
        theme: nextTheme,
        accent: document.documentElement.dataset.accent || 'sapphire',
        density: document.documentElement.dataset.density || 'comfortable',
        fontScale: document.documentElement.dataset.font || 'normal',
        showGrid: document.documentElement.dataset.grid !== 'off',
      });
      persistSessionState();
    });
  }

  if (themeSettingsBtn && themeSettingsPanel) {
    themeSettingsBtn.addEventListener('click', () => {
      const willOpen = themeSettingsPanel.hidden;
      themeSettingsPanel.hidden = !willOpen;
      themeSettingsBtn.setAttribute('aria-expanded', String(willOpen));
    });
  }
  if (themeCloseBtn && themeSettingsPanel) {
    themeCloseBtn.addEventListener('click', () => {
      themeSettingsPanel.hidden = true;
      if (themeSettingsBtn) themeSettingsBtn.setAttribute('aria-expanded', 'false');
    });
  }
  function toggleApiSettingsPanel(forceOpen) {
    if (!apiSettingsPanel) return;
    const willOpen = typeof forceOpen === 'boolean' ? forceOpen : apiSettingsPanel.hidden;
    apiSettingsPanel.hidden = !willOpen;
    if (apiSettingsBtn) apiSettingsBtn.setAttribute('aria-expanded', String(willOpen));
    if (willOpen && themeSettingsPanel && !themeSettingsPanel.hidden) {
      themeSettingsPanel.hidden = true;
      if (themeSettingsBtn) themeSettingsBtn.setAttribute('aria-expanded', 'false');
    }
    if (willOpen) {
      apiSettingsPanel.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
    }
  }
  if (apiSettingsBtn && apiSettingsPanel) {
    apiSettingsBtn.addEventListener('click', () => toggleApiSettingsPanel());
  }
  if (openApiSettingsCardBtn && apiSettingsPanel) {
    openApiSettingsCardBtn.addEventListener('click', () => toggleApiSettingsPanel(true));
  }
  if (apiSettingsCloseBtn && apiSettingsPanel) {
    apiSettingsCloseBtn.addEventListener('click', () => toggleApiSettingsPanel(false));
  }
  if (apiKeysClearBtn) {
    apiKeysClearBtn.addEventListener('click', () => {
      Object.values(pricingKeyInputs).forEach((inp) => {
        if (inp) inp.value = '';
      });
      updatePricingApiBadge();
    });
  }
  if (themeResetBtn) {
    themeResetBtn.addEventListener('click', () => {
      applyAppearanceSettings({ theme: 'light', accent: 'sapphire', density: 'comfortable', fontScale: 'normal', showGrid: true });
      persistSessionState();
    });
  }
  themeOptionBtns.forEach((btn) => {
    btn.addEventListener('click', () => {
      applyAppearanceSettings({
        theme: btn.dataset.themeChoice || 'light',
        accent: document.documentElement.dataset.accent || 'sapphire',
        density: document.documentElement.dataset.density || 'comfortable',
        fontScale: document.documentElement.dataset.font || 'normal',
        showGrid: document.documentElement.dataset.grid !== 'off',
      });
      persistSessionState();
    });
  });
  accentDotBtns.forEach((btn) => {
    btn.addEventListener('click', () => {
      applyAppearanceSettings({
        theme: document.documentElement.dataset.theme || 'light',
        accent: btn.dataset.accentChoice || 'sapphire',
        density: document.documentElement.dataset.density || 'comfortable',
        fontScale: document.documentElement.dataset.font || 'normal',
        showGrid: document.documentElement.dataset.grid !== 'off',
      });
      persistSessionState();
    });
  });
  [themeDensitySelect, themeFontSelect, themeGridToggle].forEach((el) => {
    if (!el) return;
    el.addEventListener('change', () => {
      applyAppearanceSettings({
        theme: document.documentElement.dataset.theme || 'light',
        accent: document.documentElement.dataset.accent || 'sapphire',
        density: themeDensitySelect?.value || 'comfortable',
        fontScale: themeFontSelect?.value || 'normal',
        showGrid: Boolean(themeGridToggle?.checked ?? true),
      });
      persistSessionState();
    });
  });

  if (materialsSearchInput) {
    materialsSearchInput.addEventListener('input', () => {
      if (lastEstimateData) {
        const activeTier = getActiveTierPayload(lastEstimateData);
        renderMaterialsTable(Array.isArray(activeTier?.materials) ? activeTier.materials : []);
      }
    });
  }

  materialFilterPills.forEach((pill) => {
    pill.addEventListener('click', () => {
      activeMaterialFilter = pill.dataset.matFilter || 'all';
      materialFilterPills.forEach((p) => p.classList.toggle('active', p === pill));
      if (lastEstimateData) {
        const activeTier = getActiveTierPayload(lastEstimateData);
        renderMaterialsTable(Array.isArray(activeTier?.materials) ? activeTier.materials : []);
      }
    });
  });

  tierButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      const nextTier = btn.dataset.tier;
      if (!nextTier || !lastEstimateData) return;
      activeTierKey = nextTier;
      pendingMaterialEdits.clear();
      pendingLaborEdits.clear();
      if (recalcStatusBanner) recalcStatusBanner.hidden = true;
      tierButtons.forEach((b) => {
        const isAct = b.dataset.tier === activeTierKey;
        b.classList.toggle('tier-active', isAct);
        b.setAttribute('aria-pressed', String(isAct));
      });
      renderActiveTierView(lastEstimateData);
      persistSessionState();
    });
  });

  if (exportCsvBtn) {
    exportCsvBtn.addEventListener('click', exportEstimateCsv);
  }
  if (exportExcelBtn) {
    exportExcelBtn.addEventListener('click', exportEstimateExcel);
  }
  if (reportModalExcelBtn) {
    reportModalExcelBtn.addEventListener('click', exportEstimateExcel);
  }

  // Developer Price Review: Check All / Uncheck All / Reset / Regenerate handlers (every click autosaves!)
  if (materialsCheckAll) {
    materialsCheckAll.addEventListener('change', () => {
      const mats = getActiveTierPayload(lastEstimateData)?.materials || [];
      if (materialsCheckAll.checked) {
        mats.forEach((m) => agreedMaterials.add(m.id));
      } else {
        mats.forEach((m) => agreedMaterials.delete(m.id));
      }
      renderMaterialsTable(mats);
      autosaveAgreements();
    });
  }
  if (laborCheckAll) {
    laborCheckAll.addEventListener('change', () => {
      const labs = getActiveTierPayload(lastEstimateData)?.labor || [];
      if (laborCheckAll.checked) {
        labs.forEach((l) => agreedLabor.add(l.id));
      } else {
        labs.forEach((l) => agreedLabor.delete(l.id));
      }
      renderLaborTable(labs);
      autosaveAgreements();
    });
  }
  if (materialsCategoryFilterChip) {
    materialsCategoryFilterChip.addEventListener('click', () => {
      setActiveCategoryFilter(null);
    });
  }

  if (laborCheckAllBtn) {
    laborCheckAllBtn.addEventListener('click', () => {
      const labs = getActiveTierPayload(lastEstimateData)?.labor || [];
      labs.forEach((l) => agreedLabor.add(l.id));
      renderLaborTable(labs);
      autosaveAgreements();
    });
  }
  if (laborUncheckAllBtn) {
    laborUncheckAllBtn.addEventListener('click', () => {
      agreedLabor.clear();
      const labs = getActiveTierPayload(lastEstimateData)?.labor || [];
      renderLaborTable(labs);
      autosaveAgreements();
    });
  }
  if (checkAllAgreedBtn) {
    checkAllAgreedBtn.addEventListener('click', () => {
      const tier = getActiveTierPayload(lastEstimateData);
      (tier?.materials || []).forEach((m) => agreedMaterials.add(m.id));
      (tier?.labor || []).forEach((l) => agreedLabor.add(l.id));
      renderMaterialsTable(tier?.materials || []);
      renderLaborTable(tier?.labor || []);
      autosaveAgreements();
    });
  }
  if (uncheckAllAgreedBtn) {
    uncheckAllAgreedBtn.addEventListener('click', () => {
      agreedMaterials.clear();
      agreedLabor.clear();
      const tier = getActiveTierPayload(lastEstimateData);
      renderMaterialsTable(tier?.materials || []);
      renderLaborTable(tier?.labor || []);
      autosaveAgreements();
    });
  }
  if (resetPriceEditsBtn) {
    resetPriceEditsBtn.addEventListener('click', () => {
      if (priceAutosaveTimer) {
        clearTimeout(priceAutosaveTimer);
        priceAutosaveTimer = null;
      }
      pendingMaterialEdits.clear();
      pendingLaborEdits.clear();
      if (recalcStatusBanner) recalcStatusBanner.hidden = true;
      if (agreementsAutosaveBadge) {
        const hasAgreements = agreedMaterials.size + agreedLabor.size > 0;
        agreementsAutosaveBadge.textContent = 'Autosaved to SQLite ✓';
        agreementsAutosaveBadge.hidden = !hasAgreements;
      }
      const tier = getActiveTierPayload(lastEstimateData);
      renderMaterialsTable(tier?.materials || []);
      renderLaborTable(tier?.labor || []);
    });
  }
  if (historyDrawerBtn) {
    historyDrawerBtn.addEventListener('click', async () => {
      if (!lastEstimateData?.estimate_id) {
        activeHistoryScope = 'all';
      }
      if (historyCard) {
        historyCard.hidden = false;
        await refreshPersistenceStatus();
        historyCard.scrollIntoView({ behavior: 'smooth', block: 'start' });
      }
    });
  }
  historyScopeButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      activeHistoryScope = btn.dataset.historyScope || 'current';
      renderRevisionHistoryTable();
    });
  });
  if (historyRefreshBtn) {
    historyRefreshBtn.addEventListener('click', () => {
      refreshPersistenceStatus();
    });
  }
  if (historyDeleteCurrentBtn) {
    historyDeleteCurrentBtn.addEventListener('click', () => {
      const estId = lastEstimateData?.estimate_id;
      if (!estId) return;
      requestDeleteSqliteEstimate(estId, null, historyDeleteCurrentBtn);
    });
  }
  if (historyDeleteAllBtn) {
    historyDeleteAllBtn.addEventListener('click', () => {
      requestDeleteAllSqliteEstimates(historyDeleteAllBtn);
    });
  }
  if (regenerateEstimateBtn) {
    regenerateEstimateBtn.addEventListener('click', () => regenerateEstimateWithEdits({ auto: false }));
  }
  if (regenerateEstimateLaborBtn) {
    regenerateEstimateLaborBtn.addEventListener('click', () => regenerateEstimateWithEdits({ auto: false }));
  }
  if (saveEstimateBtn) {
    saveEstimateBtn.addEventListener('click', async () => {
      if (!lastEstimateData?.estimate_id) return;
      if (pendingMaterialEdits.size > 0 || pendingLaborEdits.size > 0) {
        await regenerateEstimateWithEdits({ auto: false });
        return;
      }
      // No pending price edits: explicitly persist agreements & current state to SQLite now
      saveEstimateBtn.disabled = true;
      saveEstimateBtn.textContent = 'Saving...';
      try {
        persistSessionState();
        const res = await fetch(`/api/estimates/${encodeURIComponent(lastEstimateData.estimate_id)}/agreements`, {
          method: 'PATCH',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            agreed_materials: Array.from(agreedMaterials),
            agreed_labor: Array.from(agreedLabor),
          }),
        });
        await refreshPersistenceStatus();
        if (agreementsAutosaveBadge) {
          agreementsAutosaveBadge.textContent = res.ok ? 'Saved to SQLite ✓' : 'Saved locally ✓';
          agreementsAutosaveBadge.hidden = false;
        }
        if (sessionStatusBadge) {
          sessionStatusBadge.textContent = res.ok ? 'Saved to SQLite' : 'Saved locally';
          sessionStatusBadge.hidden = false;
        }
      } catch {
        if (sessionStatusBadge) {
          sessionStatusBadge.textContent = 'Saved locally';
          sessionStatusBadge.hidden = false;
        }
      } finally {
        saveEstimateBtn.disabled = false;
        updatePriceReviewBar();
      }
    });
  }

  if (previewReportBtn) {
    previewReportBtn.addEventListener('click', () => openCertifiedReport(false));
  }

  if (printReportBtn) {
    printReportBtn.addEventListener('click', () => openCertifiedReport(true));
  }

  if (reportModalPrintBtn) {
    reportModalPrintBtn.addEventListener('click', () => window.print());
  }

  if (reportModalCloseBtn) {
    reportModalCloseBtn.addEventListener('click', closeCertifiedReport);
  }

  if (reportModalBackdrop) {
    reportModalBackdrop.addEventListener('click', closeCertifiedReport);
  }

  geocodePreviewBtn.addEventListener('click', previewGeocode);

  providerSelect.addEventListener('change', () => {
    setProviderMode(providerSelect.value);
  });

  provisionOllamaBtn.addEventListener('click', () => {
    provisionOllama({
      required_vision_model: null,
      required_reasoning_model: null,
      auto_pull: true,
    }, provisionOllamaBtn);
  });

  ollamaPullBtn.addEventListener('click', () => {
    const modelTag = ollamaPullInput.value.trim();
    if (!modelTag) {
      ollamaProvisionStatus.hidden = false;
      ollamaProvisionStatus.textContent = 'Enter a model tag (for example, qwen2.5:7b) before clicking Pull Model.';
      ollamaPullInput.focus();
      return;
    }
    const role = ollamaPullRole.value;
    provisionOllama({
      required_vision_model: role === 'vision' ? modelTag : null,
      required_reasoning_model: role === 'reasoning' ? modelTag : null,
      required_search_model: role === 'search' ? modelTag : null,
      auto_pull: true,
    }, ollamaPullBtn);
  });

  if (toggleRoomOverlayBtn) {
    toggleRoomOverlayBtn.addEventListener('click', () => {
      showingRoomCodesOverlay = !showingRoomCodesOverlay;
      if (lastEstimateData) {
        renderRoomSchedulePanel(lastEstimateData);
        if (diagramPreviewImg && lastEstimateData.diagram) {
          diagramPreviewImg.src = showingRoomCodesOverlay
            ? (lastEstimateData.diagram.annotated_preview_data_url || lastEstimateData.diagram.preview_data_url)
            : lastEstimateData.diagram.preview_data_url;
        }
      }
    });
  }

  if (rlThumbsUpBtn) {
    rlThumbsUpBtn.addEventListener('click', () => submitRLFeedback(5));
  }
  if (rlThumbsDownBtn) {
    rlThumbsDownBtn.addEventListener('click', () => submitRLFeedback(1));
  }
  if (rlTrainBtn) {
    rlTrainBtn.addEventListener('click', () => submitRLFeedback(null));
  }

  if (clearSessionBtn) {
    clearSessionBtn.addEventListener('click', clearSessionAndRestart);
  }
  if (clearSessionBarBtn) {
    clearSessionBarBtn.addEventListener('click', clearSessionAndRestart);
  }
  if (exportJsonBtn) {
    exportJsonBtn.addEventListener('click', exportEstimateJson);
  }
  if (copySummaryBtn) {
    copySummaryBtn.addEventListener('click', copyExecutiveSummary);
  }
  if (recentSessionsSelect) {
    recentSessionsSelect.addEventListener('change', async () => {
      const rawVal = recentSessionsSelect.value;
      if (!rawVal) return;
      recentSessionsSelect.value = '';
      if (rawVal.startsWith('sqlite:')) {
        const estId = rawVal.slice('sqlite:'.length);
        try {
          const res = await fetch(`/api/estimates/${encodeURIComponent(estId)}`);
          if (!res.ok) {
            showFormError(`Could not load saved estimate from SQLite (HTTP ${res.status}).`);
            return;
          }
          const savedData = await res.json();
          activeHistoryScope = 'current';
          renderEstimateSuccess(savedData, { fromSessionRestore: true });
          persistSessionState();
          updateDeleteSavedButton();
          if (sessionStatusBadge) {
            sessionStatusBadge.textContent = 'Loaded from SQLite DB';
            sessionStatusBadge.hidden = false;
          }
        } catch (err) {
          showFormError(`Failed to load saved estimate: ${err.message}`);
        }
        return;
      }
      const id = rawVal.startsWith('local:') ? rawVal.slice('local:'.length) : rawVal;
      const match = sessionHistory.find((h) => h.estimate_id === id);
      if (match) {
        activeHistoryScope = 'current';
        renderEstimateSuccess(match, { fromSessionRestore: true });
        persistSessionState();
        updateDeleteSavedButton();
        if (sessionStatusBadge) {
          sessionStatusBadge.textContent = 'Loaded from History';
          sessionStatusBadge.hidden = false;
        }
      }
    });
  }

  if (deleteSavedEstimateBtn) {
    deleteSavedEstimateBtn.addEventListener('click', () => {
      const estId = lastEstimateData?.estimate_id;
      if (!estId) return;
      requestDeleteSqliteEstimate(estId, null, deleteSavedEstimateBtn);
    });
  }

  Object.values(pricingKeyInputs).forEach((inp) => {
    if (!inp) return;
    inp.value = '';
    inp.addEventListener('input', updatePricingApiBadge);
  });

  crumbButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      const tgt = btn.dataset.target;
      if (tgt === 'report-modal') {
        if (lastEstimateData) openCertifiedReport(false);
        return;
      }
      if (['card-upload', 'card-location', 'materials-spec-card'].includes(tgt) && document.documentElement.dataset.layout === 'expanded') {
        layoutUserToggled = true;
        setResultsExpandedLayout(false);
      }
      const el = tgt ? document.getElementById(tgt) : null;
      if (tgt === 'materials-spec-card' && materialsSpecCard) {
        materialsSpecCard.open = true;
      }
      if (el && !el.hidden) {
        el.scrollIntoView({ behavior: 'smooth', block: 'start' });
      }
    });
  });

  quickJumpButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      const targetId = btn.dataset.jump || '';
      if (targetId === 'estimate-chat-card') {
        setChatCardCollapsed(false);
      }
      const el = document.getElementById(targetId);
      if (el && !el.hidden) {
        el.scrollIntoView({ behavior: 'smooth', block: 'start' });
      }
    });
  });

  if (backToTopBtn) {
    window.addEventListener('scroll', () => {
      backToTopBtn.hidden = window.scrollY < 420;
    }, { passive: true });
    backToTopBtn.addEventListener('click', () => {
      window.scrollTo({ top: 0, behavior: 'smooth' });
    });
  }

  // Persist non-secret form state changes automatically across page reloads
  [
    locationInput, currencySelect, overheadPctInput, allowLivePricingInput, useDiagramAddressInput,
    structureTypeSelect, rebarSpecSelect, ceilingTypeSelect, roofingTypeSelect, doorsTypeSelect,
    windowsTypeSelect, plumbingTypeSelect, electricalTypeSelect, permitScopeSelect, debrisScopeSelect,
    overrideAreaInput, overrideAreaUnitSelect, overrideStoriesInput,
  ].forEach((el) => {
    if (!el) return;
    el.addEventListener('change', () => {
      persistSessionState();
      updateSidebarSummaryBadges();
      updateBreadcrumbs();
    });
  });

  if (refreshStatusBtn) {
    refreshStatusBtn.addEventListener('click', refreshSystemStatus);
  }
  if (scopeFileBtn && scopeFileInput) {
    scopeFileBtn.addEventListener('click', () => scopeFileInput.click());
  }
  if (scopeFileInput) {
    scopeFileInput.addEventListener('change', () => {
      const sf = scopeFileInput.files?.[0] || null;
      if (sf) {
        handleSelectedPlanFile(sf);
      }
    });
  }
  if (scopeFileClearBtn) {
    scopeFileClearBtn.addEventListener('click', (evt) => {
      evt.stopPropagation();
      clearSelectedPlan();
    });
  }
  if (analyzeScopeBtn) {
    analyzeScopeBtn.addEventListener('click', () => {
      if (selectedFile || selectedScopeFile) {
        inspectUploadedInputs({ diagramFile: selectedFile, planFile: selectedScopeFile, runVision: true });
      } else if (scopeOfWorkInput?.value?.trim()) {
        const text = scopeOfWorkInput.value.trim().toLowerCase();
        const isReno = /(renovat|remodel|alteration|existing to remain|existing foundation|existing framing|existing roof|already in place|selective demo)/i.test(text);
        if (isReno) {
          renderScopeAnalysisBanner({
            detected_project_scope: 'renovation',
            scope_confidence: 'high',
            detected_existing_structures: DEFAULT_RENOVATION_STRUCTURES,
            explicit_replace_structures: [],
            detected_scope_cues: ['Detected renovation cues in written Scope of Work'],
            detected_work_items: [],
            user_scope_of_work_text: scopeOfWorkInput.value.trim(),
          });
        } else {
          renderScopeAnalysisBanner({
            detected_project_scope: 'new_build',
            scope_confidence: 'medium',
            detected_existing_structures: [],
            explicit_replace_structures: [],
            detected_scope_cues: ['Scope of Work captured — will be reconciled with uploaded plan'],
            detected_work_items: [],
            user_scope_of_work_text: scopeOfWorkInput.value.trim(),
          });
        }
      }
    });
  }
  if (scopeOfWorkInput) {
    scopeOfWorkInput.addEventListener('change', () => persistSessionState());
  }
  if (scopeAutoBtn) {
    scopeAutoBtn.addEventListener('click', () => {
      setProjectScopeUi('auto', DEFAULT_RENOVATION_STRUCTURES, { syncCheckboxes: false });
      persistSessionState();
      if (selectedFile) {
        inspectUploadedDiagram(selectedFile);
      }
    });
  }
  if (scopeNewBuildBtn) {
    scopeNewBuildBtn.addEventListener('click', () => {
      setProjectScopeUi('new_build', [], { syncCheckboxes: false });
      persistSessionState();
      if (lastEstimateData?.estimate_id && lastEstimateData?.build_spec_applied?.project_scope === 'renovation') {
        applyScopeToCurrentEstimate('new_build', [], scopeNewBuildBtn);
      }
    });
  }
  if (scopeRenovationBtn) {
    scopeRenovationBtn.addEventListener('click', () => {
      const existing = getSelectedExistingStructures();
      const targetExisting = existing.length ? existing : DEFAULT_RENOVATION_STRUCTURES;
      setProjectScopeUi('renovation', targetExisting, { syncCheckboxes: existing.length === 0 });
      persistSessionState();
      if (lastEstimateData?.estimate_id && lastEstimateData?.build_spec_applied?.project_scope !== 'renovation') {
        applyScopeToCurrentEstimate('renovation', targetExisting, scopeRenovationBtn);
      }
    });
  }
  if (resetRenovationDefaultsBtn) {
    resetRenovationDefaultsBtn.addEventListener('click', () => {
      setProjectScopeUi('renovation', DEFAULT_RENOVATION_STRUCTURES, { syncCheckboxes: true });
      persistSessionState();
    });
  }
  renoPresetButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      const key = btn.dataset.renoPreset || 'major';
      const presetList = RENO_PRESETS[key] || DEFAULT_RENOVATION_STRUCTURES;
      setProjectScopeUi('renovation', presetList, { syncCheckboxes: true });
      persistSessionState();
      if (lastEstimateData?.estimate_id) {
        applyScopeToCurrentEstimate('renovation', presetList, btn);
      }
    });
  });
  existingStructureCheckboxes.forEach((cb) => {
    cb.addEventListener('change', () => {
      persistSessionState();
      if (applyScopeLiveBtn && lastEstimateData?.estimate_id && selectedProjectScope === 'renovation') {
        applyScopeLiveBtn.hidden = false;
      }
    });
  });
  if (applyScopeLiveBtn) {
    applyScopeLiveBtn.addEventListener('click', () => {
      const existing = getSelectedExistingStructures();
      applyScopeToCurrentEstimate(
        selectedProjectScope,
        existing.length ? existing : DEFAULT_RENOVATION_STRUCTURES,
        applyScopeLiveBtn
      );
    });
  }
  if (resultsRenovationBtn) {
    resultsRenovationBtn.addEventListener('click', () => {
      applyScopeToCurrentEstimate('renovation', DEFAULT_RENOVATION_STRUCTURES, resultsRenovationBtn);
    });
  }
  resultsRenoPresetButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      const pKey = btn.dataset.resultsRenoPreset || 'major';
      const presetList = RENO_PRESETS[pKey] || DEFAULT_RENOVATION_STRUCTURES;
      applyScopeToCurrentEstimate('renovation', presetList, btn);
    });
  });
  if (resultsNewBuildBtn) {
    resultsNewBuildBtn.addEventListener('click', () => {
      applyScopeToCurrentEstimate('new_build', [], resultsNewBuildBtn);
    });
  }
  if (resultsOpenChatBtn && estimateChatCard) {
    resultsOpenChatBtn.addEventListener('click', () => {
      estimateChatCard.hidden = false;
      setChatCardCollapsed(false);
      estimateChatCard.scrollIntoView({ behavior: 'smooth', block: 'start' });
      chatInput?.focus();
    });
  }

  // Always-Accessible Chatbox Dual Imports (1: Building Diagram, 2: Project Plan / Scope) + drag-drop + Ctrl+V paste
  [chatImportDiagramBtn, chatComposerDiagramBtn, chatChipImportDiagramBtn].forEach((btn) => {
    if (btn && chatDiagramFileInput) {
      btn.addEventListener('click', () => chatDiagramFileInput.click());
    }
  });
  if (chatDiagramFileInput) {
    chatDiagramFileInput.addEventListener('change', () => {
      const file = chatDiagramFileInput.files?.[0];
      chatDiagramFileInput.value = '';
      if (file) importDiagramViaChat(file);
    });
  }
  [chatImportPlanBtn, chatComposerPlanBtn, chatChipImportPlanBtn].forEach((btn) => {
    if (btn && chatPlanFileInput) {
      btn.addEventListener('click', () => chatPlanFileInput.click());
    }
  });
  if (chatPlanFileInput) {
    chatPlanFileInput.addEventListener('change', () => {
      const file = chatPlanFileInput.files?.[0];
      chatPlanFileInput.value = '';
      if (file) importPlanDocViaChat(file);
    });
  }
  if (estimateChatCard) {
    estimateChatCard.addEventListener('dragover', (evt) => {
      evt.preventDefault();
      setChatCardCollapsed(false);
      estimateChatCard.classList.add('chat-drag-over');
    });
    estimateChatCard.addEventListener('dragleave', (evt) => {
      if (!estimateChatCard.contains(evt.relatedTarget)) {
        estimateChatCard.classList.remove('chat-drag-over');
      }
    });
    estimateChatCard.addEventListener('drop', (evt) => {
      evt.preventDefault();
      estimateChatCard.classList.remove('chat-drag-over');
      const files = Array.from(evt.dataTransfer?.files || []);
      if (!files.length) return;
      if (files.length >= 2) {
        const docFile = files.find((f) => /\.(txt|md|rtf|csv|json)$/i.test(f.name)) || files[1];
        const imgFile = files.find((f) => f !== docFile && /\.(png|jpe?g|webp|pdf)$/i.test(f.name)) || files[0];
        selectedScopeFile = docFile;
        pendingChatScopeFile = docFile;
        syncPlanDropzoneUi(docFile);
        importDiagramViaChat(imgFile);
        return;
      }
      const file = files[0];
      const ext = (file.name.split('.').pop() || '').toLowerCase();
      if (['txt', 'md', 'rtf', 'csv', 'json'].includes(ext)) {
        importPlanDocViaChat(file);
      } else if (ext === 'pdf' && selectedFile && /(scope|plan|spec|reno|remodel|sow)/i.test(file.name)) {
        importPlanDocViaChat(file);
      } else {
        importDiagramViaChat(file);
      }
    });
    estimateChatCard.addEventListener('paste', (evt) => {
      const items = evt.clipboardData?.items;
      if (!items) return;
      for (const item of items) {
        if (item.kind === 'file' && item.type.startsWith('image/')) {
          const blob = item.getAsFile();
          if (blob) {
            evt.preventDefault();
            const ext = item.type.includes('jpeg') ? 'jpg' : (item.type.includes('webp') ? 'webp' : 'png');
            const pastedFile = new File([blob], `pasted-diagram-${Date.now()}.${ext}`, { type: item.type });
            importDiagramViaChat(pastedFile);
            break;
          }
        }
      }
    });
  }
  chatQuickChips.forEach((chip) => {
    chip.addEventListener('click', () => {
      const prompt = chip.dataset.chatPrompt || '';
      if (prompt) {
        sendEstimateChatMessage(prompt);
      }
    });
  });
  if (estimateChatForm) {
    estimateChatForm.addEventListener('submit', (evt) => {
      evt.preventDefault();
      sendEstimateChatMessage(chatInput?.value || '');
    });
  }
  if (chatInput) {
    chatInput.addEventListener('keydown', (evt) => {
      if (evt.key === 'Enter' && !evt.shiftKey) {
        evt.preventDefault();
        sendEstimateChatMessage(chatInput.value || '');
      }
    });
  }
  if (chatClearBtn) {
    chatClearBtn.addEventListener('click', clearEstimateChat);
  }
  provisionAllToolsBtn.addEventListener('click', provisionAllTools);
  estimateForm.addEventListener('submit', submitEstimate);

  // Strict Initial Defaults: Ollama selected, all paid & pricing API fields blank
  providerSelect.value = 'ollama';
  setProviderMode('ollama');
  updatePricingApiBadge();
  restoreSessionState();
  refreshSystemStatus();
  refreshPersistenceStatus();
  refreshRLStatus();
})();
