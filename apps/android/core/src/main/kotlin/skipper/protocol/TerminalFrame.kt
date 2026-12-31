package skipper.protocol

import java.nio.ByteBuffer

/** A binary message, which holds what a terminal shows or what is typed. See `docs/protocol.md`. */
sealed interface TerminalFrame {
    class Output(
        val channel: UInt,
        /** How much output the terminal had before these bytes. */
        val position: ULong,
        /** The screen has to be emptied first. */
        val reset: Boolean,
        val bytes: ByteArray,
    ) : TerminalFrame

    class Input(val channel: UInt, val bytes: ByteArray) : TerminalFrame

    fun encoded(): ByteArray = when (this) {
        is Output -> ByteBuffer.allocate(13 + bytes.size).put(if (reset) RESET else OUTPUT)
            .putInt(channel.toInt()).putLong(position.toLong()).put(bytes).array()
        is Input -> ByteBuffer.allocate(5 + bytes.size).put(INPUT).putInt(channel.toInt()).put(bytes).array()
    }

    companion object {
        private const val OUTPUT: Byte = 1
        private const val RESET: Byte = 2
        private const val INPUT: Byte = 3

        /** Returns null when the bytes are not a frame. */
        fun parse(data: ByteArray): TerminalFrame? {
            if (data.size < 5) return null
            val buffer = ByteBuffer.wrap(data)
            val kind = buffer.get()
            val channel = buffer.getInt().toUInt()
            fun rest() = ByteArray(buffer.remaining()).also { buffer.get(it) }
            return when (kind) {
                OUTPUT, RESET -> {
                    if (buffer.remaining() < 8) return null
                    val position = buffer.getLong().toULong()
                    Output(channel, position, kind == RESET, rest())
                }
                INPUT -> Input(channel, rest())
                else -> null
            }
        }
    }
}
