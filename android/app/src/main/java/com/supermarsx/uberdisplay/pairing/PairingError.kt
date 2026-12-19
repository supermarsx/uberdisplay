package com.supermarsx.uberdisplay.pairing

/** Every way pairing can stop short, one per message the screen can show. */
enum class PairingError {
    /** The text is not an UberDisplay pairing link at all. */
    NOT_A_CODE,

    /** A pairing link, but a version this app does not know. */
    CODE_VERSION,

    /** A pairing link with a missing or damaged field. */
    MALFORMED,

    /** The expiry in the link has passed by this device's clock. */
    EXPIRED,

    /** None of the PC's addresses accepted a connection. */
    UNREACHABLE,

    /** Connected, but the PC did not answer in time or closed the connection. */
    NO_REPLY,

    /** The PC answered with something that is not a pairing reply. */
    BAD_REPLY,

    /** The answer did not prove that it came from the PC that showed the code. */
    HOST_UNVERIFIED,

    /** The PC says the code has expired. */
    HOST_EXPIRED,

    /** The PC could not verify this device's proof. */
    HOST_BAD_PROOF,

    /** The PC says the code was already used. */
    HOST_USED,

    /** The PC is pairing with another device. */
    HOST_BUSY,

    /** The PC does not speak this version of pairing. */
    HOST_VERSION,

    /** The PC refused for a reason this app does not know. */
    HOST_REFUSED,

    /** The user left before it finished. */
    CANCELLED
}
