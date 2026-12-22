import Foundation
import RashyClient
import RashyCore

/// Design-layer helpers carried onto the baseline v0.3.0 `AppState`: the toast queue,
/// companion cursor picker, onboarding view state and the Settings/Palette
/// model helpers live here; the small stored-property block sits in
/// `AppState.swift` under `MARK: - Design surface` (Swift extensions cannot
/// add stored properties).
extension AppState {
    /// Settings > Models provider picker: pick a provider and its preselected
    /// model, restarting the brain this app started.
    func selectSettingsProvider(_ name: String) {
        if name == CustomEndpoint.providerName { selectCustomEndpointFromSettings(); return }
        provider = name
        model = ModelChoice.preselectedModel(provider: name)
        brainSettingsChanged()
    }

    /// Model suggestions for the Settings > Models browser and the ⌘K palette:
    /// the selected provider's safe models from `ModelPicks`, then its default.
    func settingsModelChoices(picks: ModelPicks = .shared) -> [ShChoice<String>] {
        let current = BrainLaunch.provider(named: provider)
        let names = [ModelChoice.preselectedModel(provider: provider, picks: picks), current.defaultModel]
            + picks.models.filter { $0.provider == current.vendor && $0.safe }.map(\.model)
        var seen = Set<String>()
        return names.filter { !$0.isEmpty && seen.insert($0).inserted }.map { ShChoice($0, $0, keywords: [provider]) }
    }
}
