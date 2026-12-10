import QtQuick
import QtTest
import ProcessLama

// The collapsible side panes: the shared toggle, the inspector's summary
// strip and the sidebar's icon rail.
Item {
    width: 400
    height: 600

    PaneToggle { id: sidebarToggle; edge: Qt.LeftEdge; open: true }
    PaneToggle { id: inspectorToggle; edge: Qt.RightEdge; open: false }
    InspectorStrip { id: strip; width: AppTheme.inspectorStripWidth; height: 600 }
    SidebarRail {
        id: rail
        width: AppTheme.sidebarRailWidth
        height: 600
        filters: [{ text: "cpu>5", count: 3, selected: true }, { text: "name:bash", count: 1, selected: false }]
    }

    TestCase {
        name: "Panes"
        when: windowShown

        function test_toggles_name_their_pane_and_direction() {
            compare(sidebarToggle.iconName, "panel-left")
            compare(sidebarToggle.text, L10n.t("collapseSidebar"))
            compare(sidebarToggle.nudgeDirection, -1)
            compare(inspectorToggle.iconName, "panel-right")
            compare(inspectorToggle.text, L10n.t("showInspector"))
            compare(inspectorToggle.nudgeDirection, -1)
            inspectorToggle.open = true
            compare(inspectorToggle.text, L10n.t("hideInspector"))
            compare(inspectorToggle.nudgeDirection, 1)
        }

        function test_toggles_fit_inside_the_collapsed_strips() {
            verify(sidebarToggle.width <= AppTheme.sidebarRailWidth)
            verify(inspectorToggle.width <= AppTheme.inspectorStripWidth)
        }

        function test_strip_without_a_selection_shows_no_metrics() {
            verify(!strip.hasProcess)
            compare(strip.displayName, L10n.t("inspector"))
        }

        function test_strip_values_split_into_number_and_unit() {
            compare(strip.parts("26.5 KB/s"), ["26.5", "KB/s"])
            compare(strip.parts("115%"), ["115%", ""])
        }

        function test_strip_trends_sum_aligned_samples() {
            compare(strip.combined([1, 2, 3], [10, 20]), [12, 23])
            compare(strip.combined(undefined, [1]), [])
        }

        function test_rail_shows_every_saved_filter() {
            const column = rail.children[0].contentItem.children[0]
            let filters = 0
            for (const child of column.children)
                if (child.iconName === "list-filter")
                    ++filters
            compare(filters, 2)
        }
    }
}
