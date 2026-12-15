import QtQuick
import QtTest
import ProcessLama

Item {
    id: host
    width: 400
    height: 300

    property real fit: 300
    HeldExtent { id: extent; fit: host.fit }

    TestCase {
        name: "HeldExtent"
        when: windowShown

        function cleanup() {
            Store.windowResizing = false
            host.fit = 300
        }

        function test_follows_fit_when_not_resizing() {
            host.fit = 250
            compare(extent.value, 250)
            host.fit = 320
            compare(extent.value, 320)
        }

        function test_keeps_the_largest_extent_while_resizing() {
            Store.windowResizing = true
            host.fit = 200
            compare(extent.value, 300)
            host.fit = 360
            compare(extent.value, 360)
            host.fit = 280
            compare(extent.value, 360)
        }

        function test_fits_again_when_the_resize_ends() {
            Store.windowResizing = true
            host.fit = 120
            compare(extent.value, 300)
            Store.windowResizing = false
            compare(extent.value, 120)
        }
    }
}
