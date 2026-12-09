

@file:Suppress("RemoveRedundantBackticks")
@file:OptIn(ExperimentalForeignApi::class)

package uniffi.hearth_uniffi

// Common helper code.
//
// Ideally this would live in a separate .kt file where it can be unittested etc
// in isolation, and perhaps even published as a re-useable package.
//
// However, it's important that the details of how this helper code works (e.g. the
// way that different builtin types are passed across the FFI) exactly match what's
// expected by the Rust code on the other side of the interface. In practice right
// now that means coming from the exact some version of `uniffi` that was used to
// compile the Rust component. The easiest way to ensure this is to bundle the Kotlin
// helpers directly inline like we're doing here.

import kotlinx.cinterop.ByteVar
import kotlinx.cinterop.COpaquePointerVar
import kotlinx.cinterop.CPointer
import kotlinx.cinterop.CValue
import kotlinx.cinterop.DoubleVar
import kotlinx.cinterop.ExperimentalForeignApi
import kotlinx.cinterop.FloatVar
import kotlinx.cinterop.IntVar
import kotlinx.cinterop.LongVar
import kotlinx.cinterop.ShortVar
import kotlinx.cinterop.get
import kotlinx.cinterop.pointed
import kotlinx.cinterop.reinterpret
import kotlinx.cinterop.set
import kotlinx.cinterop.staticCFunction
import kotlinx.cinterop.useContents
import kotlinx.cinterop.addressOf
import kotlinx.cinterop.alloc
import kotlinx.cinterop.cValue
import kotlinx.cinterop.convert
import kotlinx.cinterop.memScoped
import kotlinx.cinterop.plus
import kotlinx.cinterop.ptr
import kotlinx.cinterop.readValue
import kotlinx.cinterop.toCPointer
import kotlinx.cinterop.usePinned
import kotlin.experimental.ExperimentalNativeApi
import kotlinx.cinterop.nativeHeap
import kotlinx.cinterop.value
import kotlinx.cinterop.CFunction
import kotlinx.cinterop.write
import kotlin.coroutines.resume
import platform.posix.memcpy
import kotlin.native.ref.createCleaner
import kotlinx.atomicfu.AtomicBoolean
import kotlinx.atomicfu.atomic


internal typealias Pointer = CPointer<out kotlinx.cinterop.CPointed>
internal val NullPointer: Pointer? = null
internal fun Pointer.toLong(): Long = rawValue.toLong()
internal fun kotlin.Long.toPointer(): Pointer = requireNotNull(this.toCPointer())


public class ByteBuffer(
    internal val pointer: CPointer<kotlinx.cinterop.ByteVar>,
    internal val capacity: Int,
    internal var position: Int = 0,
) {
    public fun position(): Int = position

    public fun hasRemaining(): Boolean = capacity != position

    private fun checkRemaining(bytes: Int) {
        val remaining = capacity - position
        require(bytes <= remaining) { 
            "buffer is exhausted: required: $bytes, remaining: $remaining, capacity: $capacity, position: $position" 
        }
    }

    public fun get(): Byte {
        checkRemaining(1)
        return pointer[position++]
    }

    public fun get(bytesToRead: Int): ByteArray {
        checkRemaining(bytesToRead)
        val result = ByteArray(bytesToRead)
        if (result.isNotEmpty()) {
            result.usePinned { pinned ->
                memcpy(pinned.addressOf(0), pointer + position, bytesToRead.convert())
            }
            position += bytesToRead
        }
        return result
    }

    public fun getShort(): Short {
        checkRemaining(2)
        return (((pointer[position++].toInt() and 0xff) shl 8)
                or (pointer[position++].toInt() and 0xff)).toShort()
    }

    public fun getInt(): Int {
        checkRemaining(4)
        return (((pointer[position++].toInt() and 0xff) shl 24)
                or ((pointer[position++].toInt() and 0xff) shl 16)
                or ((pointer[position++].toInt() and 0xff) shl 8)
                or (pointer[position++].toInt() and 0xff))
    }

    public fun getLong(): Long {
        checkRemaining(8)
        return (((pointer[position++].toLong() and 0xffL) shl 56)
                or ((pointer[position++].toLong() and 0xffL) shl 48)
                or ((pointer[position++].toLong() and 0xffL) shl 40)
                or ((pointer[position++].toLong() and 0xffL) shl 32)
                or ((pointer[position++].toLong() and 0xffL) shl 24)
                or ((pointer[position++].toLong() and 0xffL) shl 16)
                or ((pointer[position++].toLong() and 0xffL) shl 8)
                or (pointer[position++].toLong() and 0xffL))
    }

    public fun getFloat(): Float = Float.fromBits(getInt())

    public fun getDouble(): Double = Double.fromBits(getLong())

    public fun put(value: Byte) {
        checkRemaining(1)
        pointer[position++] = value
    }

    public fun put(src: ByteArray) {
        checkRemaining(src.size)
        if (src.isNotEmpty()) {
            src.usePinned { pinned ->
                memcpy(pointer + position, pinned.addressOf(0), src.size.convert())
            }
            position += src.size
        }
    }

    public fun putShort(value: Short) {
        checkRemaining(2)
        pointer[position++] = (value.toInt() ushr 8 and 0xff).toByte()
        pointer[position++] = (value.toInt() and 0xff).toByte()
    }

    public fun putInt(value: Int) {
        checkRemaining(4)
        pointer[position++] = (value ushr 24 and 0xff).toByte()
        pointer[position++] = (value ushr 16 and 0xff).toByte()
        pointer[position++] = (value ushr 8 and 0xff).toByte()
        pointer[position++] = (value and 0xff).toByte()
    }

    public fun putLong(value: Long) {
        checkRemaining(8)
        pointer[position++] = (value ushr 56 and 0xffL).toByte()
        pointer[position++] = (value ushr 48 and 0xffL).toByte()
        pointer[position++] = (value ushr 40 and 0xffL).toByte()
        pointer[position++] = (value ushr 32 and 0xffL).toByte()
        pointer[position++] = (value ushr 24 and 0xffL).toByte()
        pointer[position++] = (value ushr 16 and 0xffL).toByte()
        pointer[position++] = (value ushr 8 and 0xffL).toByte()
        pointer[position++] = (value and 0xffL).toByte()
    }

    public fun putFloat(value: Float): Unit = putInt(value.toRawBits())

    public fun putDouble(value: Double): Unit = putLong(value.toRawBits())
}
public fun RustBuffer.setValue(array: RustBufferByValue) {
    this.data = array.data
    this.len = array.len
    this.capacity = array.capacity
}

internal object RustBufferHelper {
    internal fun allocValue(size: ULong = 0UL): RustBufferByValue = uniffiRustCall { status ->
        // Note: need to convert the size to a `Long` value to make this work with JVM.
        UniffiLib.ffi_hearth_uniffi_rustbuffer_alloc(size.toLong(), status)
    }.also {
        if(it.data == null) {
            throw RuntimeException("RustBuffer.alloc() returned null data pointer (size=${size})")
        }
    }

    internal fun free(buf: RustBufferByValue) = uniffiRustCall { status ->
        UniffiLib.ffi_hearth_uniffi_rustbuffer_free(buf, status)
    }
}

public typealias RustBuffer = CPointer<hearth_uniffi.cinterop.RustBuffer>

public var RustBuffer.capacity: Long
    get() = pointed.capacity
    set(value) { pointed.capacity = value }
public var RustBuffer.len: Long
    get() = pointed.len
    set(value) { pointed.len = value }
public var RustBuffer.data: Pointer?
    get() = pointed.data
    set(value) { pointed.data = value?.reinterpret() }
public fun RustBuffer.asByteBuffer(): ByteBuffer? {
    require(pointed.len <= Int.MAX_VALUE) {
        val length = pointed.len
        "cannot handle RustBuffer longer than Int.MAX_VALUE bytes: length is $length"
    }
    return ByteBuffer(
        pointed.data?.reinterpret<kotlinx.cinterop.ByteVar>() ?: return null,
        pointed.len.toInt(),
    )
}

public typealias RustBufferByValue = CValue<hearth_uniffi.cinterop.RustBuffer>
public fun RustBufferByValue(
    capacity: Long,
    len: Long,
    data: Pointer?,
): RustBufferByValue {
    return cValue<hearth_uniffi.cinterop.RustBuffer> {
        this.capacity = capacity
        this.len = len
        this.data = data?.reinterpret()
    }
}
public val RustBufferByValue.capacity: Long
    get() = useContents { capacity }
public val RustBufferByValue.len: Long
    get() = useContents { len }
public val RustBufferByValue.data: Pointer?
    get() = useContents { data }
public fun RustBufferByValue.asByteBuffer(): ByteBuffer? {
    require(len <= Int.MAX_VALUE) {
        val length = len
        "cannot handle RustBuffer longer than Int.MAX_VALUE bytes: length is $length"
    }
    return ByteBuffer(
        data?.reinterpret<kotlinx.cinterop.ByteVar>() ?: return null,
        len.toInt(),
    )
}

internal typealias ForeignBytes = CPointer<hearth_uniffi.cinterop.ForeignBytes>
internal var ForeignBytes.len: Int
    get() = pointed.len
    set(value) { pointed.len = value }
internal var ForeignBytes.data: Pointer?
    get() = pointed.data
    set(value) { pointed.data = value?.reinterpret() }

internal typealias ForeignBytesByValue = CValue<hearth_uniffi.cinterop.ForeignBytes>
internal val ForeignBytesByValue.len: Int
    get() = useContents { len }
internal val ForeignBytesByValue.data: Pointer?
    get() = useContents { data }

public interface FfiConverter<KotlinType, FfiType> {
    // Convert an FFI type to a Kotlin type
    public fun lift(value: FfiType): KotlinType

    // Convert an Kotlin type to an FFI type
    public fun lower(value: KotlinType): FfiType

    // Read a Kotlin type from a `ByteBuffer`
    public fun read(buf: ByteBuffer): KotlinType

    // Calculate bytes to allocate when creating a `RustBuffer`
    //
    // This must return at least as many bytes as the write() function will
    // write. It can return more bytes than needed, for example when writing
    // Strings we can't know the exact bytes needed until we the UTF-8
    // encoding, so we pessimistically allocate the largest size possible (3
    // bytes per codepoint).  Allocating extra bytes is not really a big deal
    // because the `RustBuffer` is short-lived.
    public fun allocationSize(value: KotlinType): ULong

    // Write a Kotlin type to a `ByteBuffer`
    public fun write(value: KotlinType, buf: ByteBuffer)

    // Lower a value into a `RustBuffer`
    //
    // This method lowers a value into a `RustBuffer` rather than the normal
    // FfiType.  It's used by the callback interface code.  Callback interface
    // returns are always serialized into a `RustBuffer` regardless of their
    // normal FFI type.
    public fun lowerIntoRustBuffer(value: KotlinType): RustBufferByValue {
        val rbuf = RustBufferHelper.allocValue(allocationSize(value))
        val bbuf = rbuf.asByteBuffer()!!
        write(value, bbuf)
        return RustBufferByValue(
            capacity = rbuf.capacity,
            len = bbuf.position().toLong(),
            data = rbuf.data,
        )
    }

    // Lift a value from a `RustBuffer`.
    //
    // This here mostly because of the symmetry with `lowerIntoRustBuffer()`.
    // It's currently only used by the `FfiConverterRustBuffer` class below.
    public fun liftFromRustBuffer(rbuf: RustBufferByValue): KotlinType {
        val byteBuf = rbuf.asByteBuffer()!!
        try {
           val item = read(byteBuf)
           if (byteBuf.hasRemaining()) {
               throw RuntimeException("junk remaining in buffer after lifting, something is very wrong!!")
           }
           return item
        } finally {
            RustBufferHelper.free(rbuf)
        }
    }
}

// FfiConverter that uses `RustBuffer` as the FfiType
public interface FfiConverterRustBuffer<KotlinType>: FfiConverter<KotlinType, RustBufferByValue> {
    override fun lift(value: RustBufferByValue): KotlinType = liftFromRustBuffer(value)
    override fun lower(value: KotlinType): RustBufferByValue = lowerIntoRustBuffer(value)
}

internal const val UNIFFI_CALL_SUCCESS = 0.toByte()
internal const val UNIFFI_CALL_ERROR = 1.toByte()
internal const val UNIFFI_CALL_UNEXPECTED_ERROR = 2.toByte()

// Default Implementations
internal fun UniffiRustCallStatus.isSuccess(): Boolean
    = code == UNIFFI_CALL_SUCCESS

internal fun UniffiRustCallStatus.isError(): Boolean
    = code == UNIFFI_CALL_ERROR

internal fun UniffiRustCallStatus.isPanic(): Boolean
    = code == UNIFFI_CALL_UNEXPECTED_ERROR

internal fun UniffiRustCallStatusByValue.isSuccess(): Boolean
    = code == UNIFFI_CALL_SUCCESS

internal fun UniffiRustCallStatusByValue.isError(): Boolean
    = code == UNIFFI_CALL_ERROR

internal fun UniffiRustCallStatusByValue.isPanic(): Boolean
    = code == UNIFFI_CALL_UNEXPECTED_ERROR

// Each top-level error class has a companion object that can lift the error from the call status's rust buffer
public interface UniffiRustCallStatusErrorHandler<E> {
    public fun lift(errorBuf: RustBufferByValue): E
}

// Helpers for calling Rust
// In practice we usually need to be synchronized to call this safely, so it doesn't
// synchronize itself

// Call a rust function that returns a Result<>.  Pass in the Error class companion that corresponds to the Err
internal inline fun <U, E: kotlin.Exception> uniffiRustCallWithError(errorHandler: UniffiRustCallStatusErrorHandler<E>, crossinline callback: (UniffiRustCallStatus) -> U): U {
    return UniffiRustCallStatusHelper.withReference() { status ->
        val returnValue = callback(status)
        uniffiCheckCallStatus(errorHandler, status)
        returnValue
    }
}

// Check `status` and throw an error if the call wasn't successful
internal fun<E: kotlin.Exception> uniffiCheckCallStatus(errorHandler: UniffiRustCallStatusErrorHandler<E>, status: UniffiRustCallStatus) {
    if (status.isSuccess()) {
        return
    } else if (status.isError()) {
        throw errorHandler.lift(status.errorBuf)
    } else if (status.isPanic()) {
        // when the rust code sees a panic, it tries to construct a rustbuffer
        // with the message.  but if that code panics, then it just sends back
        // an empty buffer.
        if (status.errorBuf.len > 0) {
            throw InternalException(FfiConverterString.lift(status.errorBuf))
        } else {
            throw InternalException("Rust panic")
        }
    } else {
        throw InternalException("Unknown rust call status: $status.code")
    }
}

// UniffiRustCallStatusErrorHandler implementation for times when we don't expect a CALL_ERROR
public object UniffiNullRustCallStatusErrorHandler: UniffiRustCallStatusErrorHandler<InternalException> {
    override fun lift(errorBuf: RustBufferByValue): InternalException {
        RustBufferHelper.free(errorBuf)
        return InternalException("Unexpected CALL_ERROR")
    }
}

// Call a rust function that returns a plain value
internal inline fun <U> uniffiRustCall(crossinline callback: (UniffiRustCallStatus) -> U): U {
    return uniffiRustCallWithError(UniffiNullRustCallStatusErrorHandler, callback)
}

internal inline fun<T> uniffiTraitInterfaceCall(
    callStatus: UniffiRustCallStatus,
    makeCall: () -> T,
    writeReturn: (T) -> Unit,
) {
    try {
        writeReturn(makeCall())
    } catch(e: kotlin.Exception) {
        callStatus.code = UNIFFI_CALL_UNEXPECTED_ERROR
        callStatus.errorBuf = FfiConverterString.lower(e.toString())
    }
}

internal inline fun<T, reified E: Throwable> uniffiTraitInterfaceCallWithError(
    callStatus: UniffiRustCallStatus,
    makeCall: () -> T,
    writeReturn: (T) -> Unit,
    lowerError: (E) -> RustBufferByValue
) {
    try {
        writeReturn(makeCall())
    } catch(e: kotlin.Exception) {
        if (e is E) {
            callStatus.code = UNIFFI_CALL_ERROR
            callStatus.errorBuf = lowerError(e)
        } else {
            callStatus.code = UNIFFI_CALL_UNEXPECTED_ERROR
            callStatus.errorBuf = FfiConverterString.lower(e.toString())
        }
    }
}

internal typealias UniffiRustCallStatus = CPointer<hearth_uniffi.cinterop.UniffiRustCallStatus>
internal var UniffiRustCallStatus.code: Byte
    get() = pointed.code
    set(value) { pointed.code = value }
internal var UniffiRustCallStatus.errorBuf: RustBufferByValue
    get() = pointed.errorBuf.readValue()
    set(value) { value.place(pointed.errorBuf.ptr) }

internal typealias UniffiRustCallStatusByValue = CValue<hearth_uniffi.cinterop.UniffiRustCallStatus>
internal fun UniffiRustCallStatusByValue(
    code: Byte,
    errorBuf: RustBufferByValue
): UniffiRustCallStatusByValue {
    return cValue<hearth_uniffi.cinterop.UniffiRustCallStatus> {
        this.code = code
        errorBuf.write(this.errorBuf.rawPtr)
    }
}
internal val UniffiRustCallStatusByValue.code: Byte
    get() = useContents { code }
internal val UniffiRustCallStatusByValue.errorBuf: RustBufferByValue
    get() = useContents { errorBuf.readValue() }

internal object UniffiRustCallStatusHelper {
    fun allocValue() = cValue<hearth_uniffi.cinterop.UniffiRustCallStatus>()
    fun <U> withReference(
        block: (UniffiRustCallStatus) -> U
    ): U {
        return memScoped {
            val status = alloc<hearth_uniffi.cinterop.UniffiRustCallStatus>()
            block(status.ptr)
        }
    }
}

internal class UniffiHandleMap<T: Any> {
    private val mapLock = kotlinx.atomicfu.locks.ReentrantLock()
    private val map = HashMap<Long, T>()

    // We'll start at 1L to prevent "Null Pointers" in native's `interpretCPointer`
    private val counter: kotlinx.atomicfu.AtomicLong = kotlinx.atomicfu.atomic(1L)

    internal val size: Int
        get() = map.size

    // Insert a new object into the handle map and get a handle for it
    internal fun insert(obj: T): Long {
        val handle = counter.getAndAdd(1)
        syncAccess { map.put(handle, obj) }
        return handle
    }

    // Get an object from the handle map
    internal fun get(handle: Long): T {
        return syncAccess { map.get(handle) } ?: throw InternalException("UniffiHandleMap.get: Invalid handle")
    }

    // Remove an entry from the handlemap and get the Kotlin object back
    internal fun remove(handle: Long): T {
        return syncAccess { map.remove(handle) } ?: throw InternalException("UniffiHandleMap.remove: Invalid handle")
    }

    internal fun <T> syncAccess(block: () -> T): T {
        mapLock.lock()
        try {
            return block()
        } finally {
            mapLock.unlock()
        }
    }
}

internal typealias ByteByReference = CPointer<ByteVar>
internal fun ByteByReference.setValue(value: Byte) {
    this.pointed.value = value
}
internal fun ByteByReference.getValue() : Byte {
    return this.pointed.value
}

internal typealias DoubleByReference = CPointer<DoubleVar>
internal fun DoubleByReference.setValue(value: Double) {
    this.pointed.value = value
}
internal fun DoubleByReference.getValue() : Double {
    return this.pointed.value
}

internal typealias FloatByReference = CPointer<FloatVar>
internal fun FloatByReference.setValue(value: Float) {
    this.pointed.value = value
}
internal fun FloatByReference.getValue() : Float {
    return this.pointed.value
}

internal typealias IntByReference = CPointer<IntVar>
internal fun IntByReference.setValue(value: Int) {
    this.pointed.value = value
}
internal fun IntByReference.getValue() : Int {
    return this.pointed.value
}

internal typealias LongByReference = CPointer<LongVar>
internal fun LongByReference.setValue(value: Long) {
    this.pointed.value = value
}
internal fun LongByReference.getValue() : Long {
    return this.pointed.value
}

internal typealias PointerByReference = CPointer<COpaquePointerVar>
internal fun PointerByReference.setValue(value: Pointer?) {
    this.pointed.value = value
}
internal fun PointerByReference.getValue(): Pointer? {
    return this.pointed.value
}

internal typealias ShortByReference = CPointer<ShortVar>
internal fun ShortByReference.setValue(value: Short) {
    this.pointed.value = value
}
internal fun ShortByReference.getValue(): Short {
    return this.pointed.value
}

// Contains loading, initialization code,
// and the FFI Function declarations.

internal typealias UniffiRustFutureContinuationCallback = hearth_uniffi.cinterop.UniffiRustFutureContinuationCallback
internal typealias UniffiForeignFutureFree = hearth_uniffi.cinterop.UniffiForeignFutureFree
internal typealias UniffiCallbackInterfaceFree = hearth_uniffi.cinterop.UniffiCallbackInterfaceFree
internal typealias UniffiForeignFuture = CPointer<hearth_uniffi.cinterop.UniffiForeignFuture>

internal var UniffiForeignFuture.`handle`: Long
    get() = pointed.`handle`
    set(value) {
        pointed.`handle` = value
    }

internal var UniffiForeignFuture.`free`: UniffiForeignFutureFree?
    get() = pointed.`free`
    set(value) {
        pointed.`free` = value
    }


internal fun UniffiForeignFuture.uniffiSetValue(other: UniffiForeignFuture) {
    `handle` = other.`handle`
    `free` = other.`free`
}
internal fun UniffiForeignFuture.uniffiSetValue(other: UniffiForeignFutureUniffiByValue) {
    `handle` = other.`handle`
    `free` = other.`free`
}

internal typealias UniffiForeignFutureUniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFuture>
internal fun UniffiForeignFutureUniffiByValue(
    `handle`: Long,
    `free`: UniffiForeignFutureFree?,
): UniffiForeignFutureUniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFuture> {
        this.`handle` = `handle`
        this.`free` = `free`
    }
}


internal val UniffiForeignFutureUniffiByValue.`handle`: Long
    get() = useContents { `handle` }

internal val UniffiForeignFutureUniffiByValue.`free`: UniffiForeignFutureFree?
    get() = useContents { `free` }

internal typealias UniffiForeignFutureStructU8 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructU8>

internal var UniffiForeignFutureStructU8.`returnValue`: Byte
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructU8.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructU8.uniffiSetValue(other: UniffiForeignFutureStructU8) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructU8.uniffiSetValue(other: UniffiForeignFutureStructU8UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructU8UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructU8>
internal fun UniffiForeignFutureStructU8UniffiByValue(
    `returnValue`: Byte,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructU8UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructU8> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructU8UniffiByValue.`returnValue`: Byte
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructU8UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteU8 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteU8
internal typealias UniffiForeignFutureStructI8 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructI8>

internal var UniffiForeignFutureStructI8.`returnValue`: Byte
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructI8.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructI8.uniffiSetValue(other: UniffiForeignFutureStructI8) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructI8.uniffiSetValue(other: UniffiForeignFutureStructI8UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructI8UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructI8>
internal fun UniffiForeignFutureStructI8UniffiByValue(
    `returnValue`: Byte,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructI8UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructI8> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructI8UniffiByValue.`returnValue`: Byte
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructI8UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteI8 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteI8
internal typealias UniffiForeignFutureStructU16 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructU16>

internal var UniffiForeignFutureStructU16.`returnValue`: Short
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructU16.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructU16.uniffiSetValue(other: UniffiForeignFutureStructU16) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructU16.uniffiSetValue(other: UniffiForeignFutureStructU16UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructU16UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructU16>
internal fun UniffiForeignFutureStructU16UniffiByValue(
    `returnValue`: Short,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructU16UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructU16> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructU16UniffiByValue.`returnValue`: Short
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructU16UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteU16 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteU16
internal typealias UniffiForeignFutureStructI16 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructI16>

internal var UniffiForeignFutureStructI16.`returnValue`: Short
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructI16.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructI16.uniffiSetValue(other: UniffiForeignFutureStructI16) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructI16.uniffiSetValue(other: UniffiForeignFutureStructI16UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructI16UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructI16>
internal fun UniffiForeignFutureStructI16UniffiByValue(
    `returnValue`: Short,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructI16UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructI16> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructI16UniffiByValue.`returnValue`: Short
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructI16UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteI16 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteI16
internal typealias UniffiForeignFutureStructU32 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructU32>

internal var UniffiForeignFutureStructU32.`returnValue`: Int
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructU32.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructU32.uniffiSetValue(other: UniffiForeignFutureStructU32) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructU32.uniffiSetValue(other: UniffiForeignFutureStructU32UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructU32UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructU32>
internal fun UniffiForeignFutureStructU32UniffiByValue(
    `returnValue`: Int,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructU32UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructU32> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructU32UniffiByValue.`returnValue`: Int
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructU32UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteU32 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteU32
internal typealias UniffiForeignFutureStructI32 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructI32>

internal var UniffiForeignFutureStructI32.`returnValue`: Int
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructI32.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructI32.uniffiSetValue(other: UniffiForeignFutureStructI32) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructI32.uniffiSetValue(other: UniffiForeignFutureStructI32UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructI32UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructI32>
internal fun UniffiForeignFutureStructI32UniffiByValue(
    `returnValue`: Int,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructI32UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructI32> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructI32UniffiByValue.`returnValue`: Int
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructI32UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteI32 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteI32
internal typealias UniffiForeignFutureStructU64 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructU64>

internal var UniffiForeignFutureStructU64.`returnValue`: Long
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructU64.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructU64.uniffiSetValue(other: UniffiForeignFutureStructU64) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructU64.uniffiSetValue(other: UniffiForeignFutureStructU64UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructU64UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructU64>
internal fun UniffiForeignFutureStructU64UniffiByValue(
    `returnValue`: Long,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructU64UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructU64> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructU64UniffiByValue.`returnValue`: Long
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructU64UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteU64 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteU64
internal typealias UniffiForeignFutureStructI64 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructI64>

internal var UniffiForeignFutureStructI64.`returnValue`: Long
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructI64.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructI64.uniffiSetValue(other: UniffiForeignFutureStructI64) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructI64.uniffiSetValue(other: UniffiForeignFutureStructI64UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructI64UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructI64>
internal fun UniffiForeignFutureStructI64UniffiByValue(
    `returnValue`: Long,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructI64UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructI64> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructI64UniffiByValue.`returnValue`: Long
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructI64UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteI64 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteI64
internal typealias UniffiForeignFutureStructF32 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructF32>

internal var UniffiForeignFutureStructF32.`returnValue`: Float
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructF32.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructF32.uniffiSetValue(other: UniffiForeignFutureStructF32) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructF32.uniffiSetValue(other: UniffiForeignFutureStructF32UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructF32UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructF32>
internal fun UniffiForeignFutureStructF32UniffiByValue(
    `returnValue`: Float,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructF32UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructF32> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructF32UniffiByValue.`returnValue`: Float
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructF32UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteF32 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteF32
internal typealias UniffiForeignFutureStructF64 = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructF64>

internal var UniffiForeignFutureStructF64.`returnValue`: Double
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructF64.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructF64.uniffiSetValue(other: UniffiForeignFutureStructF64) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructF64.uniffiSetValue(other: UniffiForeignFutureStructF64UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructF64UniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructF64>
internal fun UniffiForeignFutureStructF64UniffiByValue(
    `returnValue`: Double,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructF64UniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructF64> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructF64UniffiByValue.`returnValue`: Double
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructF64UniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteF64 = hearth_uniffi.cinterop.UniffiForeignFutureCompleteF64
internal typealias UniffiForeignFutureStructPointer = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructPointer>

internal var UniffiForeignFutureStructPointer.`returnValue`: Pointer?
    get() = pointed.`returnValue`
    set(value) {
        pointed.`returnValue` = value
    }

internal var UniffiForeignFutureStructPointer.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructPointer.uniffiSetValue(other: UniffiForeignFutureStructPointer) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructPointer.uniffiSetValue(other: UniffiForeignFutureStructPointerUniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructPointerUniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructPointer>
internal fun UniffiForeignFutureStructPointerUniffiByValue(
    `returnValue`: Pointer?,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructPointerUniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructPointer> {
        this.`returnValue` = `returnValue`
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructPointerUniffiByValue.`returnValue`: Pointer?
    get() = useContents { `returnValue` }

internal val UniffiForeignFutureStructPointerUniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompletePointer = hearth_uniffi.cinterop.UniffiForeignFutureCompletePointer
internal typealias UniffiForeignFutureStructRustBuffer = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructRustBuffer>

internal var UniffiForeignFutureStructRustBuffer.`returnValue`: RustBufferByValue
    get() = pointed.`returnValue`.readValue()
    set(value) {
        value.write(pointed.`returnValue`.rawPtr)
    }

internal var UniffiForeignFutureStructRustBuffer.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructRustBuffer.uniffiSetValue(other: UniffiForeignFutureStructRustBuffer) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructRustBuffer.uniffiSetValue(other: UniffiForeignFutureStructRustBufferUniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructRustBufferUniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructRustBuffer>
internal fun UniffiForeignFutureStructRustBufferUniffiByValue(
    `returnValue`: RustBufferByValue,
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructRustBufferUniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructRustBuffer> {
        `returnValue`.write(this.`returnValue`.rawPtr)
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructRustBufferUniffiByValue.`returnValue`: RustBufferByValue
    get() = useContents { `returnValue`.readValue() }

internal val UniffiForeignFutureStructRustBufferUniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteRustBuffer = hearth_uniffi.cinterop.UniffiForeignFutureCompleteRustBuffer
internal typealias UniffiForeignFutureStructVoid = CPointer<hearth_uniffi.cinterop.UniffiForeignFutureStructVoid>

internal var UniffiForeignFutureStructVoid.`callStatus`: UniffiRustCallStatusByValue
    get() = pointed.`callStatus`.readValue()
    set(value) {
        value.write(pointed.`callStatus`.rawPtr)
    }


internal fun UniffiForeignFutureStructVoid.uniffiSetValue(other: UniffiForeignFutureStructVoid) {
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructVoid.uniffiSetValue(other: UniffiForeignFutureStructVoidUniffiByValue) {
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructVoidUniffiByValue = CValue<hearth_uniffi.cinterop.UniffiForeignFutureStructVoid>
internal fun UniffiForeignFutureStructVoidUniffiByValue(
    `callStatus`: UniffiRustCallStatusByValue,
): UniffiForeignFutureStructVoidUniffiByValue {
    return cValue<hearth_uniffi.cinterop.UniffiForeignFutureStructVoid> {
        `callStatus`.write(this.`callStatus`.rawPtr)
    }
}


internal val UniffiForeignFutureStructVoidUniffiByValue.`callStatus`: UniffiRustCallStatusByValue
    get() = useContents { `callStatus`.readValue() }

internal typealias UniffiForeignFutureCompleteVoid = hearth_uniffi.cinterop.UniffiForeignFutureCompleteVoid




























































































































internal object UniffiLib {
    init {
    }
    // The Cleaner for the whole library
    internal val CLEANER: UniffiCleaner by lazy {
        UniffiCleaner.create()
    }

    fun uniffi_hearth_uniffi_fn_clone_hearthsession(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer? = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_clone_hearthsession(
        `ptr`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_free_hearthsession(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_free_hearthsession(
        `ptr`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_constructor_hearthsession_from_config_json(
        `configJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer? = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_constructor_hearthsession_from_config_json(
        `configJson`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_constructor_hearthsession_from_snapshot_json(
        `snapshotJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer? = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_constructor_hearthsession_from_snapshot_json(
        `snapshotJson`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_add_permission_rule_json(
        `ptr`: Pointer?,
        `ruleJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_add_permission_rule_json(
        `ptr`,
        `ruleJson`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction(
        `ptr`: Pointer?,
        `summary`: RustBufferByValue,
        `keepRecentTurns`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Int = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction(
        `ptr`,
        `summary`,
        `keepRecentTurns`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction_from_sse(
        `ptr`: Pointer?,
        `sseBytes`: RustBufferByValue,
        `keepRecentTurns`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Int = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction_from_sse(
        `ptr`,
        `sseBytes`,
        `keepRecentTurns`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_cancel(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_cancel(
        `ptr`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_checkpoints_json(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_checkpoints_json(
        `ptr`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_create_checkpoint(
        `ptr`: Pointer?,
        `label`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_create_checkpoint(
        `ptr`,
        `label`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_feed_sse_bytes(
        `ptr`: Pointer?,
        `reqId`: RustBufferByValue,
        `bytes`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_feed_sse_bytes(
        `ptr`,
        `reqId`,
        `bytes`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_finish_http(
        `ptr`: Pointer?,
        `reqId`: RustBufferByValue,
        `status`: Short,
        `transportError`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_finish_http(
        `ptr`,
        `reqId`,
        `status`,
        `transportError`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_followup(
        `ptr`: Pointer?,
        `message`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_followup(
        `ptr`,
        `message`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_fork_from_checkpoint(
        `ptr`: Pointer?,
        `checkpointId`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer? = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_fork_from_checkpoint(
        `ptr`,
        `checkpointId`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_metrics_json(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_metrics_json(
        `ptr`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_pop_followup(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_pop_followup(
        `ptr`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_push_user_message(
        `ptr`: Pointer?,
        `text`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_push_user_message(
        `ptr`,
        `text`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_push_user_parts_json(
        `ptr`: Pointer?,
        `partsJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_push_user_parts_json(
        `ptr`,
        `partsJson`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_register_skill_markdown(
        `ptr`: Pointer?,
        `markdown`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_register_skill_markdown(
        `ptr`,
        `markdown`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_remove_tool(
        `ptr`: Pointer?,
        `name`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Byte = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_remove_tool(
        `ptr`,
        `name`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_rewind_to_checkpoint(
        `ptr`: Pointer?,
        `checkpointId`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_rewind_to_checkpoint(
        `ptr`,
        `checkpointId`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_set_mode(
        `ptr`: Pointer?,
        `mode`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_set_mode(
        `ptr`,
        `mode`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_snapshot_json(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_snapshot_json(
        `ptr`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_spawn_subagent_json(
        `ptr`: Pointer?,
        `specJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer? = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_spawn_subagent_json(
        `ptr`,
        `specJson`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_steer(
        `ptr`: Pointer?,
        `message`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_steer(
        `ptr`,
        `message`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_step_json(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_step_json(
        `ptr`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval(
        `ptr`: Pointer?,
        `callId`: RustBufferByValue,
        `approved`: Byte,
        `reason`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval(
        `ptr`,
        `callId`,
        `approved`,
        `reason`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval_with_remember(
        `ptr`: Pointer?,
        `callId`: RustBufferByValue,
        `approved`: Byte,
        `rememberForSession`: Byte,
        `reason`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval_with_remember(
        `ptr`,
        `callId`,
        `approved`,
        `rememberForSession`,
        `reason`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_submit_tool_result(
        `ptr`: Pointer?,
        `callId`: RustBufferByValue,
        `outputJson`: RustBufferByValue,
        `isError`: Byte,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_submit_tool_result(
        `ptr`,
        `callId`,
        `outputJson`,
        `isError`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_submit_user_answer(
        `ptr`: Pointer?,
        `questionId`: RustBufferByValue,
        `answer`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Byte = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_submit_user_answer(
        `ptr`,
        `questionId`,
        `answer`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_method_hearthsession_upsert_tool_json(
        `ptr`: Pointer?,
        `specJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_method_hearthsession_upsert_tool_json(
        `ptr`,
        `specJson`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_func_error_codes(
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_func_error_codes(
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_func_provider_presets_json(
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_func_provider_presets_json(
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_fn_func_session_config_from_preset_json(
        `presetId`: RustBufferByValue,
        `apiKey`: RustBufferByValue,
        `modelOverride`: RustBufferByValue,
        `baseUrlOverride`: RustBufferByValue,
        `systemPrompt`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.uniffi_hearth_uniffi_fn_func_session_config_from_preset_json(
        `presetId`,
        `apiKey`,
        `modelOverride`,
        `baseUrlOverride`,
        `systemPrompt`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rustbuffer_alloc(
        `size`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.ffi_hearth_uniffi_rustbuffer_alloc(
        `size`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rustbuffer_from_bytes(
        `bytes`: ForeignBytesByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.ffi_hearth_uniffi_rustbuffer_from_bytes(
        `bytes`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rustbuffer_free(
        `buf`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rustbuffer_free(
        `buf`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rustbuffer_reserve(
        `buf`: RustBufferByValue,
        `additional`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.ffi_hearth_uniffi_rustbuffer_reserve(
        `buf`,
        `additional`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_u8(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_u8(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_u8(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_u8(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_u8(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_u8(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_u8(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Byte = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_u8(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_i8(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_i8(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_i8(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_i8(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_i8(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_i8(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_i8(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Byte = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_i8(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_u16(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_u16(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_u16(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_u16(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_u16(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_u16(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_u16(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Short = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_u16(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_i16(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_i16(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_i16(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_i16(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_i16(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_i16(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_i16(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Short = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_i16(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_u32(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_u32(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_u32(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_u32(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_u32(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_u32(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_u32(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Int = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_u32(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_i32(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_i32(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_i32(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_i32(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_i32(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_i32(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_i32(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Int = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_i32(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_u64(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_u64(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_u64(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_u64(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_u64(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_u64(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_u64(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Long = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_u64(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_i64(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_i64(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_i64(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_i64(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_i64(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_i64(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_i64(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Long = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_i64(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_f32(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_f32(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_f32(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_f32(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_f32(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_f32(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_f32(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Float = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_f32(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_f64(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_f64(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_f64(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_f64(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_f64(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_f64(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_f64(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Double = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_f64(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_pointer(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_pointer(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_pointer(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_pointer(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_pointer(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_pointer(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_pointer(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer? = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_pointer(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_rust_buffer(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_rust_buffer(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_rust_buffer(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_rust_buffer(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_rust_buffer(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_rust_buffer(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_rust_buffer(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_rust_buffer(
        `handle`,
        uniffiCallStatus,
    )
    fun ffi_hearth_uniffi_rust_future_poll_void(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_poll_void(
        `handle`,
        `callback`,
        `callbackData`,
    )
    fun ffi_hearth_uniffi_rust_future_cancel_void(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_cancel_void(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_free_void(
        `handle`: Long,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_free_void(
        `handle`,
    )
    fun ffi_hearth_uniffi_rust_future_complete_void(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit = hearth_uniffi.cinterop.ffi_hearth_uniffi_rust_future_complete_void(
        `handle`,
        uniffiCallStatus,
    )
    fun uniffi_hearth_uniffi_checksum_func_error_codes(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_func_error_codes(
    )
    fun uniffi_hearth_uniffi_checksum_func_provider_presets_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_func_provider_presets_json(
    )
    fun uniffi_hearth_uniffi_checksum_func_session_config_from_preset_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_func_session_config_from_preset_json(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_add_permission_rule_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_add_permission_rule_json(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction_from_sse(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction_from_sse(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_cancel(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_cancel(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_checkpoints_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_checkpoints_json(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_create_checkpoint(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_create_checkpoint(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_feed_sse_bytes(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_feed_sse_bytes(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_finish_http(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_finish_http(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_followup(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_followup(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_fork_from_checkpoint(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_fork_from_checkpoint(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_metrics_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_metrics_json(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_pop_followup(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_pop_followup(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_message(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_message(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_parts_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_parts_json(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_register_skill_markdown(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_register_skill_markdown(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_remove_tool(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_remove_tool(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_rewind_to_checkpoint(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_rewind_to_checkpoint(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_set_mode(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_set_mode(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_snapshot_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_snapshot_json(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_spawn_subagent_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_spawn_subagent_json(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_steer(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_steer(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_step_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_step_json(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval_with_remember(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval_with_remember(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_submit_tool_result(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_submit_tool_result(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_submit_user_answer(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_submit_user_answer(
    )
    fun uniffi_hearth_uniffi_checksum_method_hearthsession_upsert_tool_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_method_hearthsession_upsert_tool_json(
    )
    fun uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_config_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_config_json(
    )
    fun uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_snapshot_json(
    ): Short = hearth_uniffi.cinterop.uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_snapshot_json(
    )
    fun ffi_hearth_uniffi_uniffi_contract_version(
    ): Int = hearth_uniffi.cinterop.ffi_hearth_uniffi_uniffi_contract_version(
    )
    
}

public fun uniffiEnsureInitialized() {
    UniffiLib
}

// Public interface members begin here.

// The cleaner interface for Object finalization code to run.
// This is the entry point to any implementation that we're using.
//
// The cleaner registers disposables and returns cleanables, so now we are
// defining a `UniffiCleaner` with a `UniffiClenaer.Cleanable` to abstract the
// different implementations available at compile time.
public interface UniffiCleaner {
    public interface Cleanable {
        public fun clean()
    }

    public fun register(resource: Any, disposable: Disposable): UniffiCleaner.Cleanable

    public companion object
}

private class NativeCleaner : UniffiCleaner {
    override fun register(resource: Any, disposable: Disposable): UniffiCleaner.Cleanable =
        // Ignore value here. In Kotlin/Native, if a cleaner object is referenced by the resource
        // object, both objects might leak and cleanupAction won't be called.
        //
        // Since this cleanable instance will be referenced by the resource instance, ignoring
        // the resource and making the cleaner only reference the disposable prevents the cleaner
        // from making a reference cycle thus able to destroy the disposable at a proper moment.
        UniffiNativeCleanable(disposable)
}

private class UniffiNativeCleanable(val disposable: Disposable) : UniffiCleaner.Cleanable {
    private val cleanAction = UniffiNativeCleanAction(disposable)

    @Suppress("unused")
    @OptIn(ExperimentalNativeApi::class)
    private val cleaner = createCleaner(cleanAction, UniffiNativeCleanAction::clean)

    override fun clean() {
        cleanAction.clean()
    }

    private class UniffiNativeCleanAction(private val disposable: Disposable) {
        private val cleaned = atomic(false)
        fun clean() {
            if (cleaned.compareAndSet(false, true)) {
                disposable.destroy()
            }
        }
    }
}

private fun UniffiCleaner.Companion.create(): UniffiCleaner =
    NativeCleaner()


public object FfiConverterUShort: FfiConverter<UShort, Short> {
    override fun lift(value: Short): UShort {
        return value.toUShort()
    }

    override fun read(buf: ByteBuffer): UShort {
        return lift(buf.getShort())
    }

    override fun lower(value: UShort): Short {
        return value.toShort()
    }

    override fun allocationSize(value: UShort): ULong = 2UL

    override fun write(value: UShort, buf: ByteBuffer) {
        buf.putShort(value.toShort())
    }
}


public object FfiConverterUInt: FfiConverter<UInt, Int> {
    override fun lift(value: Int): UInt {
        return value.toUInt()
    }

    override fun read(buf: ByteBuffer): UInt {
        return lift(buf.getInt())
    }

    override fun lower(value: UInt): Int {
        return value.toInt()
    }

    override fun allocationSize(value: UInt): ULong = 4UL

    override fun write(value: UInt, buf: ByteBuffer) {
        buf.putInt(value.toInt())
    }
}


public object FfiConverterBoolean: FfiConverter<Boolean, Byte> {
    override fun lift(value: Byte): Boolean {
        return value.toInt() != 0
    }

    override fun read(buf: ByteBuffer): Boolean {
        return lift(buf.get())
    }

    override fun lower(value: Boolean): Byte {
        return if (value) 1.toByte() else 0.toByte()
    }

    override fun allocationSize(value: Boolean): ULong = 1UL

    override fun write(value: Boolean, buf: ByteBuffer) {
        buf.put(lower(value))
    }
}


public object FfiConverterString: FfiConverter<String, RustBufferByValue> {
    // Note: we don't inherit from FfiConverterRustBuffer, because we use a
    // special encoding when lowering/lifting.  We can use `RustBuffer.len` to
    // store our length and avoid writing it out to the buffer.
    override fun lift(value: RustBufferByValue): String {
        try {
            require(value.len <= Int.MAX_VALUE) {
        val length = value.len
        "cannot handle RustBuffer longer than Int.MAX_VALUE bytes: length is $length"
    }
            val byteArr =  value.asByteBuffer()!!.get(value.len.toInt())
            return byteArr.decodeToString()
        } finally {
            RustBufferHelper.free(value)
        }
    }

    override fun read(buf: ByteBuffer): String {
        val len = buf.getInt()
        val byteArr = buf.get(len)
        return byteArr.decodeToString()
    }

    override fun lower(value: String): RustBufferByValue {
        // TODO: prevent allocating a new byte array here
        val encoded = value.encodeToByteArray(throwOnInvalidSequence = true)
        return RustBufferHelper.allocValue(encoded.size.toULong()).apply {
            asByteBuffer()!!.put(encoded)
        }
    }

    // We aren't sure exactly how many bytes our string will be once it's UTF-8
    // encoded.  Allocate 3 bytes per UTF-16 code unit which will always be
    // enough.
    override fun allocationSize(value: String): ULong {
        val sizeForLength = 4UL
        val sizeForString = value.length.toULong() * 3UL
        return sizeForLength + sizeForString
    }

    override fun write(value: String, buf: ByteBuffer) {
        // TODO: prevent allocating a new byte array here
        val encoded = value.encodeToByteArray(throwOnInvalidSequence = true)
        buf.putInt(encoded.size)
        buf.put(encoded)
    }
}


public object FfiConverterByteArray: FfiConverterRustBuffer<ByteArray> {
    override fun read(buf: ByteBuffer): ByteArray {
        val len = buf.getInt()
        val byteArr = buf.get(len)
        return byteArr
    }
    override fun allocationSize(value: ByteArray): ULong {
        return 4UL + value.size.toULong()
    }
    override fun write(value: ByteArray, buf: ByteBuffer) {
        buf.putInt(value.size)
        buf.put(value)
    }
}



/**
 * Synchronous Sans-IO agent session handle exported to Kotlin and Swift.
 */
public actual open class HearthSession: Disposable, HearthSessionInterface {

    public constructor(pointer: Pointer) {
        this.pointer = pointer
        this.cleanable = UniffiLib.CLEANER.register(this, UniffiPointerDestroyer(pointer))
    }

    /**
     * This constructor can be used to instantiate a fake object. Only used for tests. Any
     * attempt to actually use an object constructed this way will fail as there is no
     * connected Rust object.
     */
    public actual constructor(noPointer: NoPointer) {
        this.pointer = null
        this.cleanable = UniffiLib.CLEANER.register(this, UniffiPointerDestroyer(null))
    }

    protected val pointer: Pointer?
    protected val cleanable: UniffiCleaner.Cleanable

    private val wasDestroyed: kotlinx.atomicfu.AtomicBoolean = kotlinx.atomicfu.atomic(false)
    private val callCounter: kotlinx.atomicfu.AtomicLong = kotlinx.atomicfu.atomic(1L)

    private val lock = kotlinx.atomicfu.locks.ReentrantLock()

    private fun <T> synchronized(block: () -> T): T {
        lock.lock()
        try {
            return block()
        } finally {
            lock.unlock()
        }
    }

    actual override fun destroy() {
        // Only allow a single call to this method.
        // TODO: maybe we should log a warning if called more than once?
        if (this.wasDestroyed.compareAndSet(false, true)) {
            // This decrement always matches the initial count of 1 given at creation time.
            if (this.callCounter.decrementAndGet() == 0L) {
                cleanable.clean()
            }
        }
    }

    actual override fun close() {
        synchronized { this.destroy() }
    }

    internal inline fun <R> callWithPointer(block: (ptr: Pointer) -> R): R {
        // Check and increment the call counter, to keep the object alive.
        // This needs a compare-and-set retry loop in case of concurrent updates.
        do {
            val c = this.callCounter.value
            if (c == 0L) {
                throw IllegalStateException("${this::class::simpleName} object has already been destroyed")
            }
            if (c == Long.MAX_VALUE) {
                throw IllegalStateException("${this::class::simpleName} call counter would overflow")
            }
        } while (! this.callCounter.compareAndSet(c, c + 1L))
        // Now we can safely do the method call without the pointer being freed concurrently.
        try {
            return block(this.uniffiClonePointer())
        } finally {
            // This decrement always matches the increment we performed above.
            if (this.callCounter.decrementAndGet() == 0L) {
                cleanable.clean()
            }
        }
    }

    // Use a static inner class instead of a closure so as not to accidentally
    // capture `this` as part of the cleanable's action.
    private class UniffiPointerDestroyer(private val pointer: Pointer?) : Disposable {
        override fun destroy() {
            pointer?.let { ptr ->
                uniffiRustCall { status ->
                    UniffiLib.uniffi_hearth_uniffi_fn_free_hearthsession(ptr, status)
                }
            }
        }
    }

    public fun uniffiClonePointer(): Pointer {
        return uniffiRustCall { status ->
            UniffiLib.uniffi_hearth_uniffi_fn_clone_hearthsession(pointer!!, status)
        }!!
    }

    
    /**
     * Add a session-scoped JSON-encoded `PermissionRule`.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `addPermissionRuleJson`(`ruleJson`: kotlin.String) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_add_permission_rule_json(
                    it,
                    FfiConverterString.lower(`ruleJson`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Apply a host-generated context summary, replacing older turns while keeping recent turns.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `applyCompaction`(`summary`: kotlin.String, `keepRecentTurns`: kotlin.UInt?): kotlin.UInt {
        return FfiConverterUInt.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction(
                    it,
                    FfiConverterString.lower(`summary`),
                    FfiConverterOptionalUInt.lower(`keepRecentTurns`),
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Decode raw SSE bytes returned by executing `CompactContext::summary_request`, then apply compaction.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `applyCompactionFromSse`(`sseBytes`: kotlin.ByteArray, `keepRecentTurns`: kotlin.UInt?): kotlin.UInt {
        return FfiConverterUInt.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction_from_sse(
                    it,
                    FfiConverterByteArray.lower(`sseBytes`),
                    FfiConverterOptionalUInt.lower(`keepRecentTurns`),
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Cancel the active turn and clear pending work.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `cancel`() {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_cancel(
                    it,
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Return a JSON-encoded list of `CheckpointSummary` records for this session.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `checkpointsJson`(): kotlin.String {
        return FfiConverterString.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_checkpoints_json(
                    it,
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Capture an immutable conversation checkpoint and return its ID (e.g. `"cp_1"`).
     */
    @Throws(HearthFfiException::class)
    public actual override fun `createCheckpoint`(`label`: kotlin.String?): kotlin.String {
        return FfiConverterString.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_create_checkpoint(
                    it,
                    FfiConverterOptionalString.lower(`label`),
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Feed raw SSE response bytes; returns a JSON-encoded `Vec<SessionEvent>`.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `feedSseBytes`(`reqId`: kotlin.String, `bytes`: kotlin.ByteArray): kotlin.String {
        return FfiConverterString.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_feed_sse_bytes(
                    it,
                    FfiConverterString.lower(`reqId`),
                    FfiConverterByteArray.lower(`bytes`),
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Notify the session that the streaming HTTP response finished.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `finishHttp`(`reqId`: kotlin.String, `status`: kotlin.UShort, `transportError`: kotlin.String?) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_finish_http(
                    it,
                    FfiConverterString.lower(`reqId`),
                    FfiConverterUShort.lower(`status`),
                    FfiConverterOptionalString.lower(`transportError`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Enqueue a next-turn followup message.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `followup`(`message`: kotlin.String) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_followup(
                    it,
                    FfiConverterString.lower(`message`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Fork an independent `HearthSession` starting from `checkpoint_id`.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `forkFromCheckpoint`(`checkpointId`: kotlin.String): HearthSession {
        return FfiConverterTypeHearthSession.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_fork_from_checkpoint(
                    it,
                    FfiConverterString.lower(`checkpointId`),
                    uniffiRustCallStatus,
                )
            }!!
        })
    }

    /**
     * Return a JSON-encoded `SessionMetrics` observability snapshot.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `metricsJson`(): kotlin.String {
        return FfiConverterString.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_metrics_json(
                    it,
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Pop the next queued followup message, if any.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `popFollowup`(): kotlin.String? {
        return FfiConverterOptionalString.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_pop_followup(
                    it,
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Append a user message and arm the session for the next `step()`.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `pushUserMessage`(`text`: kotlin.String) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_push_user_message(
                    it,
                    FfiConverterString.lower(`text`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Append a multimodal user turn from a JSON-encoded `Vec<UserPart>` (`text` / `image_base64`).
     */
    @Throws(HearthFfiException::class)
    public actual override fun `pushUserPartsJson`(`partsJson`: kotlin.String) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_push_user_parts_json(
                    it,
                    FfiConverterString.lower(`partsJson`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Register a `SKILL.md` document for Level-1/Level-2 progressive disclosure.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `registerSkillMarkdown`(`markdown`: kotlin.String): kotlin.String? {
        return FfiConverterOptionalString.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_register_skill_markdown(
                    it,
                    FfiConverterString.lower(`markdown`),
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Hot-remove a registered tool by name; returns `true` if removed.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `removeTool`(`name`: kotlin.String): kotlin.Boolean {
        return FfiConverterBoolean.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_remove_tool(
                    it,
                    FfiConverterString.lower(`name`),
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Rewind the session back to `checkpoint_id` and return to `Idle`.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `rewindToCheckpoint`(`checkpointId`: kotlin.String) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_rewind_to_checkpoint(
                    it,
                    FfiConverterString.lower(`checkpointId`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Switch execution mode (`"normal"` or read-only `"plan"`).
     */
    @Throws(HearthFfiException::class)
    public actual override fun `setMode`(`mode`: kotlin.String) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_set_mode(
                    it,
                    FfiConverterString.lower(`mode`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Serialize the full session state to JSON for persistence across app restarts.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `snapshotJson`(): kotlin.String {
        return FfiConverterString.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_snapshot_json(
                    it,
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Spawn an isolated child `HearthSession` from a JSON-encoded `SubagentSpec`.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `spawnSubagentJson`(`specJson`: kotlin.String): HearthSession {
        return FfiConverterTypeHearthSession.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_spawn_subagent_json(
                    it,
                    FfiConverterString.lower(`specJson`),
                    uniffiRustCallStatus,
                )
            }!!
        })
    }

    /**
     * Enqueue a step-boundary steer message ("change course NOW").
     */
    @Throws(HearthFfiException::class)
    public actual override fun `steer`(`message`: kotlin.String) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_steer(
                    it,
                    FfiConverterString.lower(`message`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Advance the state machine and return a JSON-encoded `StepOutput`.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `stepJson`(): kotlin.String {
        return FfiConverterString.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_step_json(
                    it,
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Resolve a pending high-risk tool approval request.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `submitApproval`(`callId`: kotlin.String, `approved`: kotlin.Boolean, `reason`: kotlin.String?) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval(
                    it,
                    FfiConverterString.lower(`callId`),
                    FfiConverterBoolean.lower(`approved`),
                    FfiConverterOptionalString.lower(`reason`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Resolve a pending approval request, optionally remembering an approval for the session.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `submitApprovalWithRemember`(`callId`: kotlin.String, `approved`: kotlin.Boolean, `rememberForSession`: kotlin.Boolean, `reason`: kotlin.String?) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval_with_remember(
                    it,
                    FfiConverterString.lower(`callId`),
                    FfiConverterBoolean.lower(`approved`),
                    FfiConverterBoolean.lower(`rememberForSession`),
                    FfiConverterOptionalString.lower(`reason`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Feed a completed tool execution result back into the session.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `submitToolResult`(`callId`: kotlin.String, `outputJson`: kotlin.String, `isError`: kotlin.Boolean) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_submit_tool_result(
                    it,
                    FfiConverterString.lower(`callId`),
                    FfiConverterString.lower(`outputJson`),
                    FfiConverterBoolean.lower(`isError`),
                    uniffiRustCallStatus,
                )
            }
        }
    }

    /**
     * Resolve a pending `ask_user` question; returns `false` if `question_id` is stale or unknown.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `submitUserAnswer`(`questionId`: kotlin.String, `answer`: kotlin.String): kotlin.Boolean {
        return FfiConverterBoolean.lift(callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_submit_user_answer(
                    it,
                    FfiConverterString.lower(`questionId`),
                    FfiConverterString.lower(`answer`),
                    uniffiRustCallStatus,
                )
            }
        })
    }

    /**
     * Hot-add or update a single JSON-encoded `ToolSpec` on a live session.
     */
    @Throws(HearthFfiException::class)
    public actual override fun `upsertToolJson`(`specJson`: kotlin.String) {
        callWithPointer {
            uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_method_hearthsession_upsert_tool_json(
                    it,
                    FfiConverterString.lower(`specJson`),
                    uniffiRustCallStatus,
                )
            }
        }
    }


    
    public actual companion object {
        
        /**
         * Create a new session from a JSON-encoded `SessionConfig`.
         */
        @Throws(HearthFfiException::class)
        public actual fun `fromConfigJson`(`configJson`: kotlin.String): HearthSession {
            return FfiConverterTypeHearthSession.lift(uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_constructor_hearthsession_from_config_json(
                    FfiConverterString.lower(`configJson`),
                    uniffiRustCallStatus,
                )
            }!!)
        }

        
        /**
         * Restore a previously suspended session from `to_json()`.
         */
        @Throws(HearthFfiException::class)
        public actual fun `fromSnapshotJson`(`snapshotJson`: kotlin.String): HearthSession {
            return FfiConverterTypeHearthSession.lift(uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
                UniffiLib.uniffi_hearth_uniffi_fn_constructor_hearthsession_from_snapshot_json(
                    FfiConverterString.lower(`snapshotJson`),
                    uniffiRustCallStatus,
                )
            }!!)
        }

        
    }
    
}





public object FfiConverterTypeHearthSession: FfiConverter<HearthSession, Pointer> {

    override fun lower(value: HearthSession): Pointer {
        return value.uniffiClonePointer()
    }

    override fun lift(value: Pointer): HearthSession {
        return HearthSession(value)
    }

    override fun read(buf: ByteBuffer): HearthSession {
        // The Rust code always writes pointers as 8 bytes, and will
        // fail to compile if they don't fit.
        return lift(buf.getLong().toPointer())
    }

    override fun allocationSize(value: HearthSession): ULong = 8UL

    override fun write(value: HearthSession, buf: ByteBuffer) {
        // The Rust code always expects pointers written as 8 bytes,
        // and will fail to compile if they don't fit.
        buf.putLong(lower(value).toLong())
    }
}




public object HearthFfiExceptionErrorHandler : UniffiRustCallStatusErrorHandler<HearthFfiException> {
    override fun lift(errorBuf: RustBufferByValue): HearthFfiException = FfiConverterTypeHearthFfiError.lift(errorBuf)
}

public object FfiConverterTypeHearthFfiError : FfiConverterRustBuffer<HearthFfiException> {
    override fun read(buf: ByteBuffer): HearthFfiException {
        return when (buf.getInt()) {
            1 -> HearthFfiException.InvalidPayload(
                FfiConverterString.read(buf),
                )
            2 -> HearthFfiException.Internal()
            else -> throw RuntimeException("invalid error enum value, something is very wrong!!")
        }
    }

    override fun allocationSize(value: HearthFfiException): ULong {
        return when (value) {
            is HearthFfiException.InvalidPayload -> (
                // Add the size for the Int that specifies the variant plus the size needed for all fields
                4UL
                + FfiConverterString.allocationSize(value.`detail`)
            )
            is HearthFfiException.Internal -> (
                // Add the size for the Int that specifies the variant plus the size needed for all fields
                4UL
            )
        }
    }

    override fun write(value: HearthFfiException, buf: ByteBuffer) {
        when (value) {
            is HearthFfiException.InvalidPayload -> {
                buf.putInt(1)
                FfiConverterString.write(value.`detail`, buf)
                Unit
            }
            is HearthFfiException.Internal -> {
                buf.putInt(2)
                Unit
            }
        }.let { /* this makes the `when` an expression, which ensures it is exhaustive */ }
    }
}




public object FfiConverterOptionalUInt: FfiConverterRustBuffer<kotlin.UInt?> {
    override fun read(buf: ByteBuffer): kotlin.UInt? {
        if (buf.get().toInt() == 0) {
            return null
        }
        return FfiConverterUInt.read(buf)
    }

    override fun allocationSize(value: kotlin.UInt?): ULong {
        if (value == null) {
            return 1UL
        } else {
            return 1UL + FfiConverterUInt.allocationSize(value)
        }
    }

    override fun write(value: kotlin.UInt?, buf: ByteBuffer) {
        if (value == null) {
            buf.put(0)
        } else {
            buf.put(1)
            FfiConverterUInt.write(value, buf)
        }
    }
}




public object FfiConverterOptionalString: FfiConverterRustBuffer<kotlin.String?> {
    override fun read(buf: ByteBuffer): kotlin.String? {
        if (buf.get().toInt() == 0) {
            return null
        }
        return FfiConverterString.read(buf)
    }

    override fun allocationSize(value: kotlin.String?): ULong {
        if (value == null) {
            return 1UL
        } else {
            return 1UL + FfiConverterString.allocationSize(value)
        }
    }

    override fun write(value: kotlin.String?, buf: ByteBuffer) {
        if (value == null) {
            buf.put(0)
        } else {
            buf.put(1)
            FfiConverterString.write(value, buf)
        }
    }
}




public object FfiConverterSequenceString: FfiConverterRustBuffer<List<kotlin.String>> {
    override fun read(buf: ByteBuffer): List<kotlin.String> {
        val len = buf.getInt()
        return List<kotlin.String>(len) {
            FfiConverterString.read(buf)
        }
    }

    override fun allocationSize(value: List<kotlin.String>): ULong {
        val sizeForLength = 4UL
        val sizeForItems = value.sumOf { FfiConverterString.allocationSize(it) }
        return sizeForLength + sizeForItems
    }

    override fun write(value: List<kotlin.String>, buf: ByteBuffer) {
        buf.putInt(value.size)
        value.iterator().forEach {
            FfiConverterString.write(it, buf)
        }
    }
}


/**
 * Every canonical `snake_case` error code in `hearth-proto::ErrorCode::ALL`.
 */
public actual fun `errorCodes`(): List<kotlin.String> {
    return FfiConverterSequenceString.lift(uniffiRustCall { uniffiRustCallStatus ->
        UniffiLib.uniffi_hearth_uniffi_fn_func_error_codes(
            uniffiRustCallStatus,
        )
    })
}

/**
 * JSON-encoded array of all 22 built-in declarative `ProviderPreset` entries.
 */
public actual fun `providerPresetsJson`(): kotlin.String {
    return FfiConverterString.lift(uniffiRustCall { uniffiRustCallStatus ->
        UniffiLib.uniffi_hearth_uniffi_fn_func_provider_presets_json(
            uniffiRustCallStatus,
        )
    })
}

/**
 * Build a JSON-encoded `SessionConfig` from a preset id or alias (e.g. `"claude"`, `"gemini"`, `"deepseek"`, `"ollama"`).
 */
@Throws(HearthFfiException::class)
public actual fun `sessionConfigFromPresetJson`(`presetId`: kotlin.String, `apiKey`: kotlin.String, `modelOverride`: kotlin.String?, `baseUrlOverride`: kotlin.String?, `systemPrompt`: kotlin.String): kotlin.String {
    return FfiConverterString.lift(uniffiRustCallWithError(HearthFfiExceptionErrorHandler) { uniffiRustCallStatus ->
        UniffiLib.uniffi_hearth_uniffi_fn_func_session_config_from_preset_json(
            FfiConverterString.lower(`presetId`),
            FfiConverterString.lower(`apiKey`),
            FfiConverterOptionalString.lower(`modelOverride`),
            FfiConverterOptionalString.lower(`baseUrlOverride`),
            FfiConverterString.lower(`systemPrompt`),
            uniffiRustCallStatus,
        )
    })
}


// Async support