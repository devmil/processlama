import QtQuick
import QtTest
import ProcessLama

// The card in place of the network chart while network rates are missing.
Item {
    width: 400
    height: 400

    QtObject {
        id: fakeApp
        property var settings: ({})
        property var session: ({})
        property var platform: ({})
        property int installs: 0
        property string copied: ""
        function installNetworkTelemetry() { installs++ }
        function copyNetworkInstallCommand(profileId) { copied = profileId }
    }

    NetworkSetupCard { id: card; width: 320 }

    TestCase {
        name: "NetworkSetup"
        when: windowShown

        function init() {
            fakeApp.session = {}
            fakeApp.platform = {}
            fakeApp.installs = 0
            fakeApp.copied = ""
            Store.app = fakeApp
        }
        function cleanupTestCase() { Store.app = null }

        function test_installs_the_local_service_directly() {
            const button = findChild(card, "networkSetupAction")
            compare(button.text, L10n.t("installNetworkService"))
            mouseClick(button)
            compare(fakeApp.installs, 1)
        }

        function test_ignores_clicks_while_installing() {
            fakeApp.platform = { networkInstalling: true }
            const button = findChild(card, "networkSetupAction")
            verify(button.loading)
            mouseClick(button)
            compare(fakeApp.installs, 0)
        }

        function test_a_remote_host_copies_its_command() {
            fakeApp.session = { remote: { profileId: "p1", installable: true } }
            mouseClick(findChild(card, "networkSetupAction"))
            compare(fakeApp.copied, "p1")
            compare(fakeApp.installs, 0)
        }

        function test_an_unsupported_remote_host_offers_no_install() {
            fakeApp.session = { remote: { profileId: "p1", installable: false } }
            verify(!findChild(card, "networkSetupAction").visible)
            compare(findChild(card, "networkSetupMessage").text, L10n.t("remoteCapabilityNetworkUnsupported"))
        }
    }
}
