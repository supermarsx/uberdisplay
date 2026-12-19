package com.supermarsx.uberdisplay.transport

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HostRegistryTest {
    private val wifi = HostRegistry.ROUTE_WIFI

    private fun record(
        address: String,
        last: Long,
        approval: String = HostRegistry.APPROVAL_ASK,
        label: String? = null
    ) = HostRegistry.Record(
        key = address, hostId = null, name = null, label = label, lastAddress = address,
        route = wifi, firstConnectedMs = last, lastConnectedMs = last, approval = approval, paired = false
    )

    @Test
    fun encodeAndDecodeRoundTrip() {
        val records = listOf(
            HostRegistry.Record(
                "id:abc", "abc", "Studio\tPC", "My \\ desk\nPC", "192.168.1.20", wifi, 10, 20,
                HostRegistry.APPROVAL_ALLOWED, true
            ),
            HostRegistry.Record(
                KnownHosts.USB_ACCESSORY, null, null, null, KnownHosts.USB_ACCESSORY,
                HostRegistry.ROUTE_USB_DIRECT, 5, 6, HostRegistry.APPROVAL_BLOCKED, false
            ),
            HostRegistry.Record("id:def", "def", "Laptop", null, "", "", 0, 0, HostRegistry.APPROVAL_ALLOWED, true)
        )
        assertEquals(records, HostRegistry.decode(HostRegistry.encode(records)))
        assertTrue(HostRegistry.decode(HostRegistry.encode(emptyList())).isEmpty())
    }

    @Test
    fun decodeDropsWhatDoesNotFit() {
        val good = record("10.0.0.1", 5)
        val raw = HostRegistry.encode(listOf(good)) + "\ngarbage\n\t\t\t\t\t\t1\t2\task\t0\n" +
            "10.0.0.2\t\t\t\t10.0.0.2\twifi\tsoon\t2\task\t0\n" +
            // The same key twice: the first one stands.
            "10.0.0.1\t\t\t\t10.0.0.9\twifi\t1\t2\task\t0\n" +
            // An approval this version does not know reads as "ask"; extra fields are ignored.
            "10.0.0.3\t\t\t\t10.0.0.3\twifi\t1\t2\tmaybe\t1\tfuture"
        assertEquals(
            listOf(good, record("10.0.0.3", 2).copy(firstConnectedMs = 1, paired = true)),
            HostRegistry.decode(raw)
        )
        assertTrue(HostRegistry.decode(null).isEmpty())
        assertTrue(HostRegistry.decode("").isEmpty())
    }

    @Test
    fun migratesTheListOfEarlierVersions() {
        val old = KnownHosts.encode(
            listOf(
                KnownHosts.Host("192.168.1.20", 300),
                KnownHosts.Host("127.0.0.1", 200),
                KnownHosts.Host(KnownHosts.USB_ACCESSORY, 100)
            )
        ) + "\nnot a host"
        val records = HostRegistry.decode(old)
        assertEquals(listOf("192.168.1.20", "127.0.0.1", KnownHosts.USB_ACCESSORY), records.map { it.key })
        assertEquals(records.map { it.key }, records.map { it.lastAddress })
        assertEquals(listOf(300L, 200L, 100L), records.map { it.lastConnectedMs })
        assertEquals(listOf(300L, 200L, 100L), records.map { it.firstConnectedMs })
        assertEquals(
            listOf(HostRegistry.ROUTE_NETWORK, HostRegistry.ROUTE_USB_ADB, HostRegistry.ROUTE_USB_DIRECT),
            records.map { it.route }
        )
        assertTrue(records.all { it.approval == HostRegistry.APPROVAL_ASK && !it.paired && it.hostId == null })
        // What is written back is read the same way, and the old approved set still counts.
        val merged = HostRegistry.reconcile(records, setOf("192.168.1.20", "10.0.0.9"))
        assertEquals(merged, HostRegistry.decode(HostRegistry.encode(merged)))
        assertEquals(setOf("192.168.1.20", "10.0.0.9"), HostRegistry.allowedAddresses(merged))
        assertEquals(0L, merged.first { it.key == "10.0.0.9" }.lastConnectedMs)
    }

    @Test
    fun reconcileFollowsTheApprovedSetButNeverUnblocks() {
        val records = listOf(
            record("10.0.0.1", 3, HostRegistry.APPROVAL_ALLOWED),
            record("10.0.0.2", 2, HostRegistry.APPROVAL_BLOCKED),
            record("10.0.0.3", 1)
        )
        val out = HostRegistry.reconcile(records, setOf("10.0.0.2", "10.0.0.3"))
        // Removed from the set elsewhere: no longer allowed.
        assertEquals(HostRegistry.APPROVAL_ASK, out.first { it.key == "10.0.0.1" }.approval)
        assertEquals(HostRegistry.APPROVAL_BLOCKED, out.first { it.key == "10.0.0.2" }.approval)
        assertEquals(HostRegistry.APPROVAL_ALLOWED, out.first { it.key == "10.0.0.3" }.approval)
        // A paired host that has no address yet keeps its approval.
        val paired = HostRegistry.paired(emptyList(), "abc", "Studio", null, 9)
        assertEquals(paired, HostRegistry.reconcile(paired, emptySet()))
    }

    @Test
    fun aConnectionCreatesThenUpdatesTheHost() {
        var records = HostRegistry.connected(emptyList(), "192.168.1.20", wifi, 100)
        records = HostRegistry.connected(records, "192.168.1.30", HostRegistry.ROUTE_ETHERNET, 200)
        records = HostRegistry.withLabel(records, "192.168.1.20", "  Studio   PC ")
        records = HostRegistry.connected(records, "192.168.1.20", HostRegistry.ROUTE_USB_TETHER, 300)
        assertEquals(listOf("192.168.1.20", "192.168.1.30"), records.map { it.key })
        val first = records[0]
        assertEquals(100L, first.firstConnectedMs)
        assertEquals(300L, first.lastConnectedMs)
        assertEquals(HostRegistry.ROUTE_USB_TETHER, first.route)
        assertEquals("Studio PC", first.label)
        assertEquals("Studio PC", HostRegistry.displayName(first))
        assertNull(HostRegistry.displayName(records[1]))
        // Unknown addresses are not recorded, and an unknown route falls back to a guess.
        assertEquals(records, HostRegistry.connected(records, "?", wifi, 400))
        assertEquals(records, HostRegistry.connected(records, "", wifi, 400))
        assertEquals(
            HostRegistry.ROUTE_USB_ADB,
            HostRegistry.connected(emptyList(), "127.0.0.1", "", 1).single().route
        )
        assertEquals(
            HostRegistry.ROUTE_USB_DIRECT,
            HostRegistry.connected(emptyList(), KnownHosts.USB_ACCESSORY, "", 1).single().route
        )
    }

    @Test
    fun onlyUndecidedHostsAreDroppedWhenTheListIsFull() {
        var records = HostRegistry.connected(emptyList(), "10.1.0.1", wifi, 1)
        records = HostRegistry.withApproval(records, "10.1.0.1", HostRegistry.APPROVAL_BLOCKED)
        records = HostRegistry.connected(records, "10.1.0.2", wifi, 2)
        records = HostRegistry.withLabel(records, "10.1.0.2", "Old laptop")
        records = HostRegistry.paired(records, "abc", "Studio", "10.1.0.3", 3)
        for (i in 1..60) records = HostRegistry.connected(records, "10.0.0.$i", wifi, 10L + i)
        assertEquals(HostRegistry.MAX_HOSTS, records.size)
        assertEquals("10.0.0.60", records.first().key)
        assertTrue(records.any { it.key == "10.1.0.1" })
        assertTrue(records.any { it.key == "10.1.0.2" })
        assertTrue(records.any { it.key == "id:abc" })
        assertFalse(records.any { it.key == "10.0.0.1" })
    }

    @Test
    fun pairingCreatesAnAllowedPairedHost() {
        val records = HostRegistry.paired(emptyList(), " abc ", " Studio PC ", null, 50)
        val host = records.single()
        assertEquals("id:abc", host.key)
        assertEquals("abc", host.hostId)
        assertEquals("Studio PC", host.name)
        assertEquals("", host.lastAddress)
        assertEquals(HostRegistry.APPROVAL_ALLOWED, host.approval)
        assertTrue(host.paired)
        assertEquals("Studio PC", HostRegistry.displayName(host))
        // Without an address there is nothing the listener could let in yet.
        assertTrue(HostRegistry.allowedAddresses(records).isEmpty())
        assertTrue(HostRegistry.paired(emptyList(), "  ", "x", null, 1).isEmpty())
    }

    @Test
    fun pairingTakesOverTheHostAlreadySeenAtThatAddress() {
        var records = HostRegistry.connected(emptyList(), "192.168.1.20", wifi, 100)
        records = HostRegistry.withLabel(records, "192.168.1.20", "Desk")
        records = HostRegistry.connected(records, "192.168.1.30", wifi, 150)
        records = HostRegistry.paired(records, "abc", "Studio PC", "192.168.1.20", 200)
        assertEquals(2, records.size)
        val host = records.first { it.hostId == "abc" }
        assertEquals("Desk", host.label)
        assertEquals("Studio PC", host.name)
        assertEquals("192.168.1.20", host.lastAddress)
        assertEquals(wifi, host.route)
        assertEquals(100L, host.firstConnectedMs)
        assertEquals(200L, host.lastConnectedMs)
        assertEquals(setOf("192.168.1.20"), HostRegistry.allowedAddresses(records))

        // Pairing again from a new address updates the same host, and unblocks it.
        records = HostRegistry.withApproval(records, "id:abc", HostRegistry.APPROVAL_BLOCKED)
        records = HostRegistry.paired(records, "abc", "", "192.168.1.77", 300)
        val again = records.first { it.hostId == "abc" }
        assertEquals(2, records.size)
        assertEquals("Studio PC", again.name)
        assertEquals("Desk", again.label)
        assertEquals("192.168.1.77", again.lastAddress)
        assertEquals(100L, again.firstConnectedMs)
        assertEquals(HostRegistry.APPROVAL_ALLOWED, again.approval)

        // Its next connection is counted on the paired host, not on a new one.
        records = HostRegistry.connected(records, "192.168.1.77", wifi, 400)
        assertEquals(2, records.size)
        assertEquals(400L, records.first { it.hostId == "abc" }.lastConnectedMs)
        assertEquals("id:abc", HostRegistry.find(records, "192.168.1.77")?.key)
        assertNull(HostRegistry.find(records, "192.168.1.99"))
    }

    @Test
    fun renameForgetAndApproval() {
        var records = HostRegistry.connected(emptyList(), "10.0.0.1", wifi, 1)
        records = HostRegistry.withLabel(records, "10.0.0.1", "Desk")
        assertEquals("Desk", records.single().label)
        records = HostRegistry.withLabel(records, "10.0.0.1", "   ")
        assertNull(records.single().label)
        records = HostRegistry.withApproval(records, "10.0.0.1", "nonsense")
        assertEquals(HostRegistry.APPROVAL_ASK, records.single().approval)
        records = HostRegistry.withAddressAllowed(records, "10.0.0.1")
        records = HostRegistry.withAddressAllowed(records, "10.0.0.2")
        assertEquals(setOf("10.0.0.1", "10.0.0.2"), HostRegistry.allowedAddresses(records))
        records = HostRegistry.without(records, "10.0.0.1")
        assertEquals(listOf("10.0.0.2"), records.map { it.key })
    }

    @Test
    fun aBlockedHostIsDeniedByAdmissionInEveryMode() {
        var records = HostRegistry.connected(emptyList(), "192.168.1.20", wifi, 1)
        records = HostRegistry.connected(records, "127.0.0.1", HostRegistry.ROUTE_USB_ADB, 2)
        records = HostRegistry.connected(records, KnownHosts.USB_ACCESSORY, HostRegistry.ROUTE_USB_DIRECT, 3)
        for (key in records.map { it.key }) {
            records = HostRegistry.withApproval(records, key, HostRegistry.APPROVAL_BLOCKED)
        }
        val blocked = HostRegistry.blockedAddresses(records)
        assertEquals(setOf("192.168.1.20", "127.0.0.1", KnownHosts.USB_ACCESSORY), blocked)

        for (allow in listOf("anyone", "approved", "single")) {
            val settings = ConnectionSettings(
                allow = allow, singleHost = "192.168.1.20", approved = setOf("192.168.1.20"),
                blocked = blocked, usbMode = true
            )
            assertEquals(
                HostPolicy.Decision.DENY,
                HostPolicy.decide(settings, "192.168.1.20", false, HostPolicy.NetKind.WIFI)
            )
            assertEquals(
                HostPolicy.Decision.DENY,
                HostPolicy.decide(settings, "127.0.0.1", true, HostPolicy.NetKind.LOOPBACK)
            )
            assertTrue(HostPolicy.blocked(settings, KnownHosts.USB_ACCESSORY))
            // Another PC is judged as before.
            assertFalse(HostPolicy.blocked(settings, "192.168.1.30"))
        }
        assertEquals(
            HostPolicy.Decision.ALLOW,
            HostPolicy.decide(ConnectionSettings(blocked = blocked), "192.168.1.30", false)
        )
    }

    @Test
    fun anAllowedHostSatisfiesOnlyPcsIApprove() {
        var records = HostRegistry.connected(emptyList(), "192.168.1.20", wifi, 1)
        records = HostRegistry.connected(records, "192.168.1.30", wifi, 2)
        records = HostRegistry.withApproval(records, "192.168.1.20", HostRegistry.APPROVAL_ALLOWED)
        records = HostRegistry.paired(records, "abc", "Studio", "192.168.1.40", 3)
        val settings = ConnectionSettings(
            allow = "approved",
            approved = HostRegistry.allowedAddresses(records),
            blocked = HostRegistry.blockedAddresses(records)
        )
        assertEquals(HostPolicy.Decision.ALLOW, HostPolicy.decide(settings, "192.168.1.20", false))
        assertEquals(HostPolicy.Decision.ALLOW, HostPolicy.decide(settings, "192.168.1.40", false))
        assertEquals(HostPolicy.Decision.ASK, HostPolicy.decide(settings, "192.168.1.30", false))
    }

    @Test
    fun routesFollowTheInterfaceTheHostArrivedOn() {
        assertEquals(HostRegistry.ROUTE_WIFI, HostRegistry.routeOf(HostPolicy.NetKind.WIFI))
        assertEquals(HostRegistry.ROUTE_ETHERNET, HostRegistry.routeOf(HostPolicy.NetKind.ETHERNET))
        assertEquals(HostRegistry.ROUTE_USB_ADB, HostRegistry.routeOf(HostPolicy.NetKind.LOOPBACK))
        assertEquals(HostRegistry.ROUTE_USB_TETHER, HostRegistry.routeOf(HostPolicy.NetKind.USB))
        assertEquals(HostRegistry.ROUTE_NETWORK, HostRegistry.routeOf(HostPolicy.NetKind.OTHER))
        assertTrue(HostRegistry.isUsbRoute(HostRegistry.ROUTE_USB_TETHER))
        assertFalse(HostRegistry.isUsbRoute(HostRegistry.ROUTE_WIFI))
    }
}
