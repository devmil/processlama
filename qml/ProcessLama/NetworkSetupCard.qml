import QtQuick
import Meridian

// Takes the network history chart's place while the host reports no network
// rates: says why and installs the local service from here, or copies a remote
// host's install command and links the guide.
Rectangle {
    id: root

    readonly property var remote: Store.session.remote ?? null
    readonly property bool installable: remote === null || remote.installable === true
    readonly property bool installing: remote === null && (Store.platform.networkInstalling ?? false)

    width: parent ? parent.width : 0
    height: content.height + 2 * Theme.space.s5
    radius: Theme.radius.md
    color: Theme.colors.paneAlt

    Column {
        id: content
        x: Theme.space.s5
        y: Theme.space.s5
        width: parent.width - 2 * Theme.space.s5
        spacing: Theme.space.s4

        Row {
            width: parent.width
            spacing: Theme.space.s3
            MeridianIcon {
                id: icon
                anchors.verticalCenter: parent.verticalCenter
                name: "shield-alert"
                iconSize: MeridianIcon.Small
                color: Theme.colors.warning
            }
            MeridianText {
                width: parent.width - icon.width - parent.spacing
                role: MeridianText.Label
                wrapMode: Text.Wrap
                text: L10n.t("networkTelemetryUnavailable")
            }
        }
        MeridianText {
            objectName: "networkSetupMessage"
            width: parent.width
            role: MeridianText.Caption
            color: Theme.colors.inkMuted
            wrapMode: Text.Wrap
            text: root.remote === null ? L10n.t("networkServiceSetupMessage")
                : root.installable ? L10n.t("remoteCapabilityNetworkMissing")
                : L10n.t("remoteCapabilityNetworkUnsupported")
        }
        Flow {
            width: parent.width
            spacing: Theme.space.s3
            MeridianButton {
                objectName: "networkSetupAction"
                visible: root.installable
                controlSize: MeridianButton.Small
                variant: root.remote === null ? MeridianButton.Primary : MeridianButton.Secondary
                loading: root.installing
                text: root.remote === null ? L10n.t("installNetworkService") : L10n.t("remoteCapabilityCopyInstallCommand")
                onActivated: {
                    if (root.remote === null)
                        Store.app.installNetworkTelemetry()
                    else
                        Store.app.copyNetworkInstallCommand(root.remote.profileId)
                }
            }
            MeridianButton {
                visible: root.remote !== null
                controlSize: MeridianButton.Small
                variant: MeridianButton.Quiet
                text: L10n.t("remoteHostSetupGuide")
                onActivated: Store.actions.openSetupGuide()
            }
        }
    }
}
