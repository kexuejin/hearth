

@file:Suppress("RemoveRedundantBackticks")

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

import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Structure
import android.os.Build
import androidx.annotation.RequiresApi


internal typealias Pointer = com.sun.jna.Pointer
internal val NullPointer: Pointer? = com.sun.jna.Pointer.NULL
internal fun Pointer.toLong(): Long = Pointer.nativeValue(this)
internal fun kotlin.Long.toPointer() = com.sun.jna.Pointer(this)


@kotlin.jvm.JvmInline
public value class ByteBuffer(private val inner: java.nio.ByteBuffer) {
    init {
        inner.order(java.nio.ByteOrder.BIG_ENDIAN)
    }

    public fun internal(): java.nio.ByteBuffer = inner

    public fun limit(): Int = inner.limit()

    public fun position(): Int = inner.position()

    public fun hasRemaining(): Boolean = inner.hasRemaining()

    public fun get(): Byte = inner.get()

    public fun get(bytesToRead: Int): ByteArray = ByteArray(bytesToRead).apply(inner::get)

    public fun getShort(): Short = inner.getShort()

    public fun getInt(): Int = inner.getInt()

    public fun getLong(): Long = inner.getLong()

    public fun getFloat(): Float = inner.getFloat()

    public fun getDouble(): Double = inner.getDouble()

    public fun put(value: Byte) {
        inner.put(value)
    }

    public fun put(src: ByteArray) {
        inner.put(src)
    }

    public fun putShort(value: Short) {
        inner.putShort(value)
    }

    public fun putInt(value: Int) {
        inner.putInt(value)
    }

    public fun putLong(value: Long) {
        inner.putLong(value)
    }

    public fun putFloat(value: Float) {
        inner.putFloat(value)
    }

    public fun putDouble(value: Double) {
        inner.putDouble(value)
    }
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

@Structure.FieldOrder("capacity", "len", "data")
public open class RustBufferStruct(
    // Note: `capacity` and `len` are actually `ULong` values, but JVM only supports signed values.
    // When dealing with these fields, make sure to call `toULong()`.
    @JvmField public var capacity: Long,
    @JvmField public var len: Long,
    @JvmField public var data: Pointer?,
) : Structure() {
    public constructor(): this(0.toLong(), 0.toLong(), null)

    public class ByValue(
        capacity: Long,
        len: Long,
        data: Pointer?,
    ): RustBuffer(capacity, len, data), Structure.ByValue {
        public constructor(): this(0.toLong(), 0.toLong(), null)
    }

    /**
     * The equivalent of the `*mut RustBuffer` type.
     * Required for callbacks taking in an out pointer.
     *
     * Size is the sum of all values in the struct.
     */
    public class ByReference(
        capacity: Long,
        len: Long,
        data: Pointer?,
    ): RustBuffer(capacity, len, data), Structure.ByReference {
        public constructor(): this(0.toLong(), 0.toLong(), null)
    }
}

public typealias RustBuffer = RustBufferStruct
public typealias RustBufferByValue = RustBufferStruct.ByValue

internal fun RustBuffer.asByteBuffer(): ByteBuffer? {
    require(this.len <= Int.MAX_VALUE) {
        val length = this.len
        "cannot handle RustBuffer longer than Int.MAX_VALUE bytes: length is $length"
    }
    return ByteBuffer(data?.getByteBuffer(0L, this.len) ?: return null)
}

internal fun RustBufferByValue.asByteBuffer(): ByteBuffer? {
    require(this.len <= Int.MAX_VALUE) {
        val length = this.len
        "cannot handle RustBuffer longer than Int.MAX_VALUE bytes: length is $length"
    }
    return ByteBuffer(data?.getByteBuffer(0L, this.len) ?: return null)
}

// This is a helper for safely passing byte references into the rust code.
// It's not actually used at the moment, because there aren't many things that you
// can take a direct pointer to in the JVM, and if we're going to copy something
// then we might as well copy it into a `RustBuffer`. But it's here for API
// completeness.

@Structure.FieldOrder("len", "data")
internal open class ForeignBytesStruct : Structure() {
    @JvmField var len: Int = 0
    @JvmField var data: Pointer? = null

    internal class ByValue : ForeignBytes(), Structure.ByValue
}
internal typealias ForeignBytes = ForeignBytesStruct
internal typealias ForeignBytesByValue = ForeignBytesStruct.ByValue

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

@Structure.FieldOrder("code", "errorBuf")
internal open class UniffiRustCallStatusStruct(
    @JvmField public var code: Byte,
    @JvmField public var errorBuf: RustBufferByValue,
) : Structure() {
    internal constructor(): this(0.toByte(), RustBufferByValue())

    internal class ByValue(
        code: Byte,
        errorBuf: RustBufferByValue,
    ): UniffiRustCallStatusStruct(code, errorBuf), Structure.ByValue {
        internal constructor(): this(0.toByte(), RustBufferByValue())
    }
    internal class ByReference(
        code: Byte,
        errorBuf: RustBufferByValue,
    ): UniffiRustCallStatusStruct(code, errorBuf), Structure.ByReference {
        internal constructor(): this(0.toByte(), RustBufferByValue())
    }
}

internal typealias UniffiRustCallStatus = UniffiRustCallStatusStruct.ByReference
internal typealias UniffiRustCallStatusByValue = UniffiRustCallStatusStruct.ByValue

internal object UniffiRustCallStatusHelper {
    internal fun allocValue() = UniffiRustCallStatusByValue()
    internal fun <U> withReference(block: (UniffiRustCallStatus) -> U): U {
        val status = UniffiRustCallStatus()
        return block(status)
    }
}

internal class UniffiHandleMap<T: Any> {
    private val map = java.util.concurrent.ConcurrentHashMap<Long, T>()
    private val counter: kotlinx.atomicfu.AtomicLong = kotlinx.atomicfu.atomic(1L)

    internal val size: Int
        get() = map.size

    // Insert a new object into the handle map and get a handle for it
    internal fun insert(obj: T): Long {
        val handle = counter.getAndAdd(1)
        map[handle] = obj
        return handle
    }

    // Get an object from the handle map
    internal fun get(handle: Long): T {
        return map[handle] ?: throw InternalException("UniffiHandleMap.get: Invalid handle")
    }

    // Remove an entry from the handlemap and get the Kotlin object back
    internal fun remove(handle: Long): T {
        return map.remove(handle) ?: throw InternalException("UniffiHandleMap.remove: Invalid handle")
    }
}

internal typealias ByteByReference = com.sun.jna.ptr.ByteByReference
internal typealias DoubleByReference = com.sun.jna.ptr.DoubleByReference
internal typealias FloatByReference = com.sun.jna.ptr.FloatByReference
internal typealias IntByReference = com.sun.jna.ptr.IntByReference
internal typealias LongByReference = com.sun.jna.ptr.LongByReference
internal typealias PointerByReference = com.sun.jna.ptr.PointerByReference
internal typealias ShortByReference = com.sun.jna.ptr.ShortByReference

// Contains loading, initialization code,
// and the FFI Function declarations in a com.sun.jna.Library.

// Define FFI callback types
internal interface UniffiRustFutureContinuationCallback: com.sun.jna.Callback {
    public fun callback(`data`: Long,`pollResult`: Byte,)
}
internal interface UniffiForeignFutureFree: com.sun.jna.Callback {
    public fun callback(`handle`: Long,)
}
internal interface UniffiCallbackInterfaceFree: com.sun.jna.Callback {
    public fun callback(`handle`: Long,)
}
@Structure.FieldOrder("handle", "free")
internal open class UniffiForeignFutureStruct(
    @JvmField public var `handle`: Long,
    @JvmField public var `free`: UniffiForeignFutureFree?,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `handle` = 0.toLong(),
        
        `free` = null,
        
    )

    internal class UniffiByValue(
        `handle`: Long,
        `free`: UniffiForeignFutureFree?,
    ): UniffiForeignFuture(`handle`,`free`,), Structure.ByValue
}

internal typealias UniffiForeignFuture = UniffiForeignFutureStruct

internal fun UniffiForeignFuture.uniffiSetValue(other: UniffiForeignFuture) {
    `handle` = other.`handle`
    `free` = other.`free`
}
internal fun UniffiForeignFuture.uniffiSetValue(other: UniffiForeignFutureUniffiByValue) {
    `handle` = other.`handle`
    `free` = other.`free`
}

internal typealias UniffiForeignFutureUniffiByValue = UniffiForeignFutureStruct.UniffiByValue
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructU8Struct(
    @JvmField public var `returnValue`: Byte,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0.toByte(),
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Byte,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructU8(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructU8 = UniffiForeignFutureStructU8Struct

internal fun UniffiForeignFutureStructU8.uniffiSetValue(other: UniffiForeignFutureStructU8) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructU8.uniffiSetValue(other: UniffiForeignFutureStructU8UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructU8UniffiByValue = UniffiForeignFutureStructU8Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteU8: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructU8UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructI8Struct(
    @JvmField public var `returnValue`: Byte,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0.toByte(),
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Byte,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructI8(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructI8 = UniffiForeignFutureStructI8Struct

internal fun UniffiForeignFutureStructI8.uniffiSetValue(other: UniffiForeignFutureStructI8) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructI8.uniffiSetValue(other: UniffiForeignFutureStructI8UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructI8UniffiByValue = UniffiForeignFutureStructI8Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteI8: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructI8UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructU16Struct(
    @JvmField public var `returnValue`: Short,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0.toShort(),
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Short,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructU16(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructU16 = UniffiForeignFutureStructU16Struct

internal fun UniffiForeignFutureStructU16.uniffiSetValue(other: UniffiForeignFutureStructU16) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructU16.uniffiSetValue(other: UniffiForeignFutureStructU16UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructU16UniffiByValue = UniffiForeignFutureStructU16Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteU16: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructU16UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructI16Struct(
    @JvmField public var `returnValue`: Short,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0.toShort(),
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Short,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructI16(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructI16 = UniffiForeignFutureStructI16Struct

internal fun UniffiForeignFutureStructI16.uniffiSetValue(other: UniffiForeignFutureStructI16) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructI16.uniffiSetValue(other: UniffiForeignFutureStructI16UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructI16UniffiByValue = UniffiForeignFutureStructI16Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteI16: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructI16UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructU32Struct(
    @JvmField public var `returnValue`: Int,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0,
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Int,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructU32(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructU32 = UniffiForeignFutureStructU32Struct

internal fun UniffiForeignFutureStructU32.uniffiSetValue(other: UniffiForeignFutureStructU32) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructU32.uniffiSetValue(other: UniffiForeignFutureStructU32UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructU32UniffiByValue = UniffiForeignFutureStructU32Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteU32: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructU32UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructI32Struct(
    @JvmField public var `returnValue`: Int,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0,
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Int,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructI32(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructI32 = UniffiForeignFutureStructI32Struct

internal fun UniffiForeignFutureStructI32.uniffiSetValue(other: UniffiForeignFutureStructI32) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructI32.uniffiSetValue(other: UniffiForeignFutureStructI32UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructI32UniffiByValue = UniffiForeignFutureStructI32Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteI32: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructI32UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructU64Struct(
    @JvmField public var `returnValue`: Long,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0.toLong(),
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Long,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructU64(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructU64 = UniffiForeignFutureStructU64Struct

internal fun UniffiForeignFutureStructU64.uniffiSetValue(other: UniffiForeignFutureStructU64) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructU64.uniffiSetValue(other: UniffiForeignFutureStructU64UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructU64UniffiByValue = UniffiForeignFutureStructU64Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteU64: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructU64UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructI64Struct(
    @JvmField public var `returnValue`: Long,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0.toLong(),
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Long,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructI64(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructI64 = UniffiForeignFutureStructI64Struct

internal fun UniffiForeignFutureStructI64.uniffiSetValue(other: UniffiForeignFutureStructI64) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructI64.uniffiSetValue(other: UniffiForeignFutureStructI64UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructI64UniffiByValue = UniffiForeignFutureStructI64Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteI64: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructI64UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructF32Struct(
    @JvmField public var `returnValue`: Float,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0.0f,
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Float,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructF32(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructF32 = UniffiForeignFutureStructF32Struct

internal fun UniffiForeignFutureStructF32.uniffiSetValue(other: UniffiForeignFutureStructF32) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructF32.uniffiSetValue(other: UniffiForeignFutureStructF32UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructF32UniffiByValue = UniffiForeignFutureStructF32Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteF32: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructF32UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructF64Struct(
    @JvmField public var `returnValue`: Double,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = 0.0,
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Double,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructF64(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructF64 = UniffiForeignFutureStructF64Struct

internal fun UniffiForeignFutureStructF64.uniffiSetValue(other: UniffiForeignFutureStructF64) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructF64.uniffiSetValue(other: UniffiForeignFutureStructF64UniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructF64UniffiByValue = UniffiForeignFutureStructF64Struct.UniffiByValue
internal interface UniffiForeignFutureCompleteF64: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructF64UniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructPointerStruct(
    @JvmField public var `returnValue`: Pointer?,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = NullPointer,
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: Pointer?,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructPointer(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructPointer = UniffiForeignFutureStructPointerStruct

internal fun UniffiForeignFutureStructPointer.uniffiSetValue(other: UniffiForeignFutureStructPointer) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructPointer.uniffiSetValue(other: UniffiForeignFutureStructPointerUniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructPointerUniffiByValue = UniffiForeignFutureStructPointerStruct.UniffiByValue
internal interface UniffiForeignFutureCompletePointer: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructPointerUniffiByValue,)
}
@Structure.FieldOrder("returnValue", "callStatus")
internal open class UniffiForeignFutureStructRustBufferStruct(
    @JvmField public var `returnValue`: RustBufferByValue,
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `returnValue` = RustBufferHelper.allocValue(),
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `returnValue`: RustBufferByValue,
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructRustBuffer(`returnValue`,`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructRustBuffer = UniffiForeignFutureStructRustBufferStruct

internal fun UniffiForeignFutureStructRustBuffer.uniffiSetValue(other: UniffiForeignFutureStructRustBuffer) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructRustBuffer.uniffiSetValue(other: UniffiForeignFutureStructRustBufferUniffiByValue) {
    `returnValue` = other.`returnValue`
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructRustBufferUniffiByValue = UniffiForeignFutureStructRustBufferStruct.UniffiByValue
internal interface UniffiForeignFutureCompleteRustBuffer: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructRustBufferUniffiByValue,)
}
@Structure.FieldOrder("callStatus")
internal open class UniffiForeignFutureStructVoidStruct(
    @JvmField public var `callStatus`: UniffiRustCallStatusByValue,
) : com.sun.jna.Structure() {
    internal constructor(): this(
        
        `callStatus` = UniffiRustCallStatusHelper.allocValue(),
        
    )

    internal class UniffiByValue(
        `callStatus`: UniffiRustCallStatusByValue,
    ): UniffiForeignFutureStructVoid(`callStatus`,), Structure.ByValue
}

internal typealias UniffiForeignFutureStructVoid = UniffiForeignFutureStructVoidStruct

internal fun UniffiForeignFutureStructVoid.uniffiSetValue(other: UniffiForeignFutureStructVoid) {
    `callStatus` = other.`callStatus`
}
internal fun UniffiForeignFutureStructVoid.uniffiSetValue(other: UniffiForeignFutureStructVoidUniffiByValue) {
    `callStatus` = other.`callStatus`
}

internal typealias UniffiForeignFutureStructVoidUniffiByValue = UniffiForeignFutureStructVoidStruct.UniffiByValue
internal interface UniffiForeignFutureCompleteVoid: com.sun.jna.Callback {
    public fun callback(`callbackData`: Long,`result`: UniffiForeignFutureStructVoidUniffiByValue,)
}




























































































































@Synchronized
private fun findLibraryName(componentName: String): String {
    val libOverride = System.getProperty("uniffi.component.$componentName.libraryOverride")
    if (libOverride != null) {
        return libOverride
    }
    return "hearth_uniffi"
}

// For large crates we prevent `MethodTooLargeException` (see #2340)
// N.B. the name of the extension is very misleading, since it is 
// rather `InterfaceTooLargeException`, caused by too many methods 
// in the interface for large crates.
//
// By splitting the otherwise huge interface into two parts
// * UniffiLib 
// * IntegrityCheckingUniffiLib (this)
// we allow for ~2x as many methods in the UniffiLib interface.
// 
// The `ffi_uniffi_contract_version` method and all checksum methods are put 
// into `IntegrityCheckingUniffiLib` and these methods are called only once,
// when the library is loaded.
internal object IntegrityCheckingUniffiLib : Library {
    init {
        Native.register(IntegrityCheckingUniffiLib::class.java, findLibraryName("hearth_uniffi"))
        uniffiCheckContractApiVersion()
        uniffiCheckApiChecksums()
    }

    private fun uniffiCheckContractApiVersion() {
        // Get the bindings contract version from our ComponentInterface
        val bindingsContractVersion = 29
        // Get the scaffolding contract version by calling the into the dylib
        val scaffoldingContractVersion = ffi_hearth_uniffi_uniffi_contract_version()
        if (bindingsContractVersion != scaffoldingContractVersion) {
            throw RuntimeException("UniFFI contract version mismatch: try cleaning and rebuilding your project")
        }
    }
    private fun uniffiCheckApiChecksums() {
        if (uniffi_hearth_uniffi_checksum_func_error_codes() != 13631.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_func_provider_presets_json() != 6924.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_func_session_config_from_preset_json() != 18808.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_add_permission_rule_json() != 10562.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction() != 65377.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction_from_sse() != 21557.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_cancel() != 27981.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_checkpoints_json() != 52233.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_create_checkpoint() != 26045.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_feed_sse_bytes() != 49682.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_finish_http() != 14935.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_followup() != 35772.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_fork_from_checkpoint() != 55975.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_metrics_json() != 27599.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_pop_followup() != 62078.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_message() != 52675.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_parts_json() != 26319.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_register_skill_markdown() != 10422.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_remove_tool() != 44623.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_rewind_to_checkpoint() != 4953.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_set_mode() != 63350.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_snapshot_json() != 42596.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_spawn_subagent_json() != 46354.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_steer() != 39461.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_step_json() != 58938.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval() != 8776.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval_with_remember() != 18858.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_submit_tool_result() != 4497.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_submit_user_answer() != 49870.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_method_hearthsession_upsert_tool_json() != 41033.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_config_json() != 26100.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
        if (uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_snapshot_json() != 7794.toShort()) {
            throw RuntimeException("UniFFI API checksum mismatch: try cleaning and rebuilding your project")
        }
    }

    // Integrity check functions only
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_func_error_codes(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_func_provider_presets_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_func_session_config_from_preset_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_add_permission_rule_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction_from_sse(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_cancel(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_checkpoints_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_create_checkpoint(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_feed_sse_bytes(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_finish_http(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_followup(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_fork_from_checkpoint(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_metrics_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_pop_followup(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_message(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_parts_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_register_skill_markdown(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_remove_tool(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_rewind_to_checkpoint(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_set_mode(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_snapshot_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_spawn_subagent_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_steer(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_step_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval_with_remember(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_submit_tool_result(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_submit_user_answer(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_method_hearthsession_upsert_tool_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_config_json(
    ): Short
    @JvmStatic
    external fun uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_snapshot_json(
    ): Short
    @JvmStatic
    external fun ffi_hearth_uniffi_uniffi_contract_version(
    ): Int
}

// A JNA Library to expose the extern-C FFI definitions.
// This is an implementation detail which will be called internally by the public API.
internal object UniffiLib : Library {

    init {
        IntegrityCheckingUniffiLib
        Native.register(UniffiLib::class.java, findLibraryName("hearth_uniffi"))
        // No need to check the contract version and checksums, since 
        // we already did that with `IntegrityCheckingUniffiLib` above.
    }
    // The Cleaner for the whole library
    internal val CLEANER: UniffiCleaner by lazy {
        UniffiCleaner.create()
    }
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_clone_hearthsession(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer?
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_free_hearthsession(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_constructor_hearthsession_from_config_json(
        `configJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer?
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_constructor_hearthsession_from_snapshot_json(
        `snapshotJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer?
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_add_permission_rule_json(
        `ptr`: Pointer?,
        `ruleJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction(
        `ptr`: Pointer?,
        `summary`: RustBufferByValue,
        `keepRecentTurns`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Int
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction_from_sse(
        `ptr`: Pointer?,
        `sseBytes`: RustBufferByValue,
        `keepRecentTurns`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Int
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_cancel(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_checkpoints_json(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_create_checkpoint(
        `ptr`: Pointer?,
        `label`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_feed_sse_bytes(
        `ptr`: Pointer?,
        `reqId`: RustBufferByValue,
        `bytes`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_finish_http(
        `ptr`: Pointer?,
        `reqId`: RustBufferByValue,
        `status`: Short,
        `transportError`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_followup(
        `ptr`: Pointer?,
        `message`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_fork_from_checkpoint(
        `ptr`: Pointer?,
        `checkpointId`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer?
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_metrics_json(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_pop_followup(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_push_user_message(
        `ptr`: Pointer?,
        `text`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_push_user_parts_json(
        `ptr`: Pointer?,
        `partsJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_register_skill_markdown(
        `ptr`: Pointer?,
        `markdown`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_remove_tool(
        `ptr`: Pointer?,
        `name`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Byte
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_rewind_to_checkpoint(
        `ptr`: Pointer?,
        `checkpointId`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_set_mode(
        `ptr`: Pointer?,
        `mode`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_snapshot_json(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_spawn_subagent_json(
        `ptr`: Pointer?,
        `specJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer?
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_steer(
        `ptr`: Pointer?,
        `message`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_step_json(
        `ptr`: Pointer?,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval(
        `ptr`: Pointer?,
        `callId`: RustBufferByValue,
        `approved`: Byte,
        `reason`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval_with_remember(
        `ptr`: Pointer?,
        `callId`: RustBufferByValue,
        `approved`: Byte,
        `rememberForSession`: Byte,
        `reason`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_submit_tool_result(
        `ptr`: Pointer?,
        `callId`: RustBufferByValue,
        `outputJson`: RustBufferByValue,
        `isError`: Byte,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_submit_user_answer(
        `ptr`: Pointer?,
        `questionId`: RustBufferByValue,
        `answer`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Byte
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_method_hearthsession_upsert_tool_json(
        `ptr`: Pointer?,
        `specJson`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_func_error_codes(
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_func_provider_presets_json(
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun uniffi_hearth_uniffi_fn_func_session_config_from_preset_json(
        `presetId`: RustBufferByValue,
        `apiKey`: RustBufferByValue,
        `modelOverride`: RustBufferByValue,
        `baseUrlOverride`: RustBufferByValue,
        `systemPrompt`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun ffi_hearth_uniffi_rustbuffer_alloc(
        `size`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun ffi_hearth_uniffi_rustbuffer_from_bytes(
        `bytes`: ForeignBytesByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun ffi_hearth_uniffi_rustbuffer_free(
        `buf`: RustBufferByValue,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rustbuffer_reserve(
        `buf`: RustBufferByValue,
        `additional`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_u8(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_u8(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_u8(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_u8(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Byte
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_i8(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_i8(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_i8(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_i8(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Byte
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_u16(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_u16(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_u16(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_u16(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Short
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_i16(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_i16(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_i16(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_i16(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Short
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_u32(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_u32(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_u32(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_u32(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Int
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_i32(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_i32(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_i32(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_i32(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Int
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_u64(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_u64(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_u64(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_u64(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Long
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_i64(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_i64(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_i64(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_i64(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Long
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_f32(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_f32(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_f32(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_f32(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Float
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_f64(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_f64(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_f64(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_f64(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Double
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_pointer(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_pointer(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_pointer(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_pointer(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Pointer?
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_rust_buffer(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_rust_buffer(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_rust_buffer(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_rust_buffer(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): RustBufferByValue
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_poll_void(
        `handle`: Long,
        `callback`: UniffiRustFutureContinuationCallback,
        `callbackData`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_cancel_void(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_free_void(
        `handle`: Long,
    ): Unit
    @JvmStatic
    external fun ffi_hearth_uniffi_rust_future_complete_void(
        `handle`: Long,
        uniffiCallStatus: UniffiRustCallStatus,
    ): Unit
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
// The fallback Jna cleaner, which is available for both Android, and the JVM.
private class UniffiJnaCleaner : UniffiCleaner {
    private val cleaner = com.sun.jna.internal.Cleaner.getCleaner()

    override fun register(resource: Any, disposable: Disposable): UniffiCleaner.Cleanable =
        UniffiJnaCleanable(cleaner.register(resource, UniffiCleanerAction(disposable)))
}

private class UniffiJnaCleanable(
    private val cleanable: com.sun.jna.internal.Cleaner.Cleanable,
) : UniffiCleaner.Cleanable {
    override fun clean() = cleanable.clean()
}

private class UniffiCleanerAction(private val disposable: Disposable): Runnable {
    override fun run() {
        disposable.destroy()
    }
}

// The SystemCleaner, available from API Level 33.
// Some API Level 33 OSes do not support using it, so we require API Level 34.
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
private class AndroidSystemCleaner : UniffiCleaner {
    private val cleaner = android.system.SystemCleaner.cleaner()

    override fun register(resource: Any, disposable: Disposable): UniffiCleaner.Cleanable =
        AndroidSystemCleanable(cleaner.register(resource, UniffiCleanerAction(disposable)))
}

@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
private class AndroidSystemCleanable(
    private val cleanable: java.lang.ref.Cleaner.Cleanable,
) : UniffiCleaner.Cleanable {
    override fun clean() = cleanable.clean()
}

private fun UniffiCleaner.Companion.create(): UniffiCleaner {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
        try {
            return AndroidSystemCleaner()
        } catch (_: IllegalAccessError) {
            // (For Compose preview) Fallback to UniffiJnaCleaner if AndroidSystemCleaner is
            // unavailable, even for API level 34 or higher.
        }
    }
    return UniffiJnaCleaner()
}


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