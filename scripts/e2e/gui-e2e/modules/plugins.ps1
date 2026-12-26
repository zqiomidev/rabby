# Module: plugins (skeleton, pending)
#
# Planned coverage for built-in plugins once the backend/GUI plugin work merges:
#   - logging and command-bar built-in plugins are enabled by default
#   - a built-in plugin can be disabled and shows a degraded-state notice
#   - sending from the command bar through the GUI plugin keeps source=gui
#
# TODO(plugin merge): enable this module in run-gui-e2e.ps1 and replace the
# placeholder below with real assertions. Do NOT add hard-coded failing checks
# before the backend/GUI plugin integration exists.
#
# This function is intentionally a no-op skeleton; the module registry marks
# it Enabled=$false so -ListModules shows it as pending and -Module all skips
# it with a clear notice.

function Invoke-GuiE2EPlugins {
  Write-Host "[gui-e2e][plugins] pending backend/GUI plugin integration"
  Write-Host "  TODO: built-in logging/command-bar default enabled, disable + degraded notice, source=gui via GUI plugin"
}
