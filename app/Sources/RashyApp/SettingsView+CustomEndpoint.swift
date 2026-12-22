import RashyClient
import RashyCore
import SwiftUI

extension SettingsView {
    /// The provider the Models pane shows: the custom editor while it is
    /// being set up, else the selected provider.
    var settingsProvider: String { editingCustomEndpoint ? CustomEndpoint.providerName : state.provider }

    @ViewBuilder var customEndpointProviderRow: some View {
        ShField("Provider") {
            ShDropdown("Provider", items: BrainLaunch.providers.map { .init($0.name, $0.name) },
                       selection: settingsProvider, placeholder: settingsProvider) { name in
                editingCustomEndpoint = name == CustomEndpoint.providerName
                if !editingCustomEndpoint && name != state.provider { state.selectSettingsProvider(name) }
            }
        }
        .frame(width: settingsProvider == CustomEndpoint.providerName ? 185 : 142)
    }

    @ViewBuilder var customEndpointSection: some View {
        CustomEndpointFields(state: state, draftBaseURL: state.customEndpoint.baseURL,
                             draftModel: state.customEndpoint.model) {
            editingCustomEndpoint = false
        }
        brainConnectionFields
    }
}
