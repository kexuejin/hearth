#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>


typedef struct RustBuffer
{
    int64_t capacity;
    int64_t len;
    uint8_t *_Nullable data;
} RustBuffer;

typedef struct ForeignBytes
{
    int32_t len;
    const uint8_t *_Nullable data;
} ForeignBytes;

typedef struct UniffiRustCallStatus {
  int8_t code;
  RustBuffer errorBuf;
} UniffiRustCallStatus;

// Public interface members begin here.


// Contains loading, initialization code,
// and the FFI Function declarations.

typedef void (*UniffiRustFutureContinuationCallback)(int64_t, int8_t
    );

typedef void (*UniffiForeignFutureFree)(int64_t
    );

typedef void (*UniffiCallbackInterfaceFree)(int64_t
    );

typedef struct UniffiForeignFuture {
    int64_t handle;
    UniffiForeignFutureFree free;
} UniffiForeignFuture;

typedef struct UniffiForeignFutureStructU8 {
    int8_t returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructU8;

typedef void (*UniffiForeignFutureCompleteU8)(int64_t, UniffiForeignFutureStructU8
    );

typedef struct UniffiForeignFutureStructI8 {
    int8_t returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructI8;

typedef void (*UniffiForeignFutureCompleteI8)(int64_t, UniffiForeignFutureStructI8
    );

typedef struct UniffiForeignFutureStructU16 {
    int16_t returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructU16;

typedef void (*UniffiForeignFutureCompleteU16)(int64_t, UniffiForeignFutureStructU16
    );

typedef struct UniffiForeignFutureStructI16 {
    int16_t returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructI16;

typedef void (*UniffiForeignFutureCompleteI16)(int64_t, UniffiForeignFutureStructI16
    );

typedef struct UniffiForeignFutureStructU32 {
    int32_t returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructU32;

typedef void (*UniffiForeignFutureCompleteU32)(int64_t, UniffiForeignFutureStructU32
    );

typedef struct UniffiForeignFutureStructI32 {
    int32_t returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructI32;

typedef void (*UniffiForeignFutureCompleteI32)(int64_t, UniffiForeignFutureStructI32
    );

typedef struct UniffiForeignFutureStructU64 {
    int64_t returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructU64;

typedef void (*UniffiForeignFutureCompleteU64)(int64_t, UniffiForeignFutureStructU64
    );

typedef struct UniffiForeignFutureStructI64 {
    int64_t returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructI64;

typedef void (*UniffiForeignFutureCompleteI64)(int64_t, UniffiForeignFutureStructI64
    );

typedef struct UniffiForeignFutureStructF32 {
    float returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructF32;

typedef void (*UniffiForeignFutureCompleteF32)(int64_t, UniffiForeignFutureStructF32
    );

typedef struct UniffiForeignFutureStructF64 {
    double returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructF64;

typedef void (*UniffiForeignFutureCompleteF64)(int64_t, UniffiForeignFutureStructF64
    );

typedef struct UniffiForeignFutureStructPointer {
    void * returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructPointer;

typedef void (*UniffiForeignFutureCompletePointer)(int64_t, UniffiForeignFutureStructPointer
    );

typedef struct UniffiForeignFutureStructRustBuffer {
    RustBuffer returnValue;
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructRustBuffer;

typedef void (*UniffiForeignFutureCompleteRustBuffer)(int64_t, UniffiForeignFutureStructRustBuffer
    );

typedef struct UniffiForeignFutureStructVoid {
    UniffiRustCallStatus callStatus;
} UniffiForeignFutureStructVoid;

typedef void (*UniffiForeignFutureCompleteVoid)(int64_t, UniffiForeignFutureStructVoid
    );

void * uniffi_hearth_uniffi_fn_clone_hearthsession(void * ptr, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_free_hearthsession(void * ptr, UniffiRustCallStatus *_Nonnull out_status
);
void * uniffi_hearth_uniffi_fn_constructor_hearthsession_from_config_json(RustBuffer configJson, UniffiRustCallStatus *_Nonnull out_status
);
void * uniffi_hearth_uniffi_fn_constructor_hearthsession_from_snapshot_json(RustBuffer snapshotJson, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_add_permission_rule_json(void * ptr, RustBuffer ruleJson, UniffiRustCallStatus *_Nonnull out_status
);
int32_t uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction(void * ptr, RustBuffer summary, RustBuffer keepRecentTurns, UniffiRustCallStatus *_Nonnull out_status
);
int32_t uniffi_hearth_uniffi_fn_method_hearthsession_apply_compaction_from_sse(void * ptr, RustBuffer sseBytes, RustBuffer keepRecentTurns, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_cancel(void * ptr, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer uniffi_hearth_uniffi_fn_method_hearthsession_checkpoints_json(void * ptr, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer uniffi_hearth_uniffi_fn_method_hearthsession_create_checkpoint(void * ptr, RustBuffer label, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer uniffi_hearth_uniffi_fn_method_hearthsession_feed_sse_bytes(void * ptr, RustBuffer reqId, RustBuffer bytes, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_finish_http(void * ptr, RustBuffer reqId, int16_t status, RustBuffer transportError, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_followup(void * ptr, RustBuffer message, UniffiRustCallStatus *_Nonnull out_status
);
void * uniffi_hearth_uniffi_fn_method_hearthsession_fork_from_checkpoint(void * ptr, RustBuffer checkpointId, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer uniffi_hearth_uniffi_fn_method_hearthsession_metrics_json(void * ptr, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer uniffi_hearth_uniffi_fn_method_hearthsession_pop_followup(void * ptr, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_push_user_message(void * ptr, RustBuffer text, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_push_user_parts_json(void * ptr, RustBuffer partsJson, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer uniffi_hearth_uniffi_fn_method_hearthsession_register_skill_markdown(void * ptr, RustBuffer markdown, UniffiRustCallStatus *_Nonnull out_status
);
int8_t uniffi_hearth_uniffi_fn_method_hearthsession_remove_tool(void * ptr, RustBuffer name, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_rewind_to_checkpoint(void * ptr, RustBuffer checkpointId, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_set_mode(void * ptr, RustBuffer mode, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer uniffi_hearth_uniffi_fn_method_hearthsession_snapshot_json(void * ptr, UniffiRustCallStatus *_Nonnull out_status
);
void * uniffi_hearth_uniffi_fn_method_hearthsession_spawn_subagent_json(void * ptr, RustBuffer specJson, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_steer(void * ptr, RustBuffer message, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer uniffi_hearth_uniffi_fn_method_hearthsession_step_json(void * ptr, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval(void * ptr, RustBuffer callId, int8_t approved, RustBuffer reason, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_submit_approval_with_remember(void * ptr, RustBuffer callId, int8_t approved, int8_t rememberForSession, RustBuffer reason, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_submit_tool_result(void * ptr, RustBuffer callId, RustBuffer outputJson, int8_t isError, UniffiRustCallStatus *_Nonnull out_status
);
int8_t uniffi_hearth_uniffi_fn_method_hearthsession_submit_user_answer(void * ptr, RustBuffer questionId, RustBuffer answer, UniffiRustCallStatus *_Nonnull out_status
);
void uniffi_hearth_uniffi_fn_method_hearthsession_upsert_tool_json(void * ptr, RustBuffer specJson, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer uniffi_hearth_uniffi_fn_func_error_codes(UniffiRustCallStatus *_Nonnull out_status
    
);
RustBuffer uniffi_hearth_uniffi_fn_func_provider_presets_json(UniffiRustCallStatus *_Nonnull out_status
    
);
RustBuffer uniffi_hearth_uniffi_fn_func_session_config_from_preset_json(RustBuffer presetId, RustBuffer apiKey, RustBuffer modelOverride, RustBuffer baseUrlOverride, RustBuffer systemPrompt, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer ffi_hearth_uniffi_rustbuffer_alloc(int64_t size, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer ffi_hearth_uniffi_rustbuffer_from_bytes(ForeignBytes bytes, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rustbuffer_free(RustBuffer buf, UniffiRustCallStatus *_Nonnull out_status
);
RustBuffer ffi_hearth_uniffi_rustbuffer_reserve(RustBuffer buf, int64_t additional, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_u8(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_u8(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_u8(int64_t handle
);
int8_t ffi_hearth_uniffi_rust_future_complete_u8(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_i8(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_i8(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_i8(int64_t handle
);
int8_t ffi_hearth_uniffi_rust_future_complete_i8(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_u16(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_u16(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_u16(int64_t handle
);
int16_t ffi_hearth_uniffi_rust_future_complete_u16(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_i16(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_i16(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_i16(int64_t handle
);
int16_t ffi_hearth_uniffi_rust_future_complete_i16(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_u32(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_u32(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_u32(int64_t handle
);
int32_t ffi_hearth_uniffi_rust_future_complete_u32(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_i32(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_i32(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_i32(int64_t handle
);
int32_t ffi_hearth_uniffi_rust_future_complete_i32(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_u64(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_u64(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_u64(int64_t handle
);
int64_t ffi_hearth_uniffi_rust_future_complete_u64(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_i64(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_i64(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_i64(int64_t handle
);
int64_t ffi_hearth_uniffi_rust_future_complete_i64(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_f32(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_f32(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_f32(int64_t handle
);
float ffi_hearth_uniffi_rust_future_complete_f32(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_f64(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_f64(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_f64(int64_t handle
);
double ffi_hearth_uniffi_rust_future_complete_f64(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_pointer(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_pointer(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_pointer(int64_t handle
);
void * ffi_hearth_uniffi_rust_future_complete_pointer(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_rust_buffer(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_rust_buffer(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_rust_buffer(int64_t handle
);
RustBuffer ffi_hearth_uniffi_rust_future_complete_rust_buffer(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
void ffi_hearth_uniffi_rust_future_poll_void(int64_t handle, UniffiRustFutureContinuationCallback callback, int64_t callbackData
);
void ffi_hearth_uniffi_rust_future_cancel_void(int64_t handle
);
void ffi_hearth_uniffi_rust_future_free_void(int64_t handle
);
void ffi_hearth_uniffi_rust_future_complete_void(int64_t handle, UniffiRustCallStatus *_Nonnull out_status
);
int16_t uniffi_hearth_uniffi_checksum_func_error_codes(void
    
);
int16_t uniffi_hearth_uniffi_checksum_func_provider_presets_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_func_session_config_from_preset_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_add_permission_rule_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_apply_compaction_from_sse(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_cancel(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_checkpoints_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_create_checkpoint(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_feed_sse_bytes(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_finish_http(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_followup(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_fork_from_checkpoint(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_metrics_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_pop_followup(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_message(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_push_user_parts_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_register_skill_markdown(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_remove_tool(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_rewind_to_checkpoint(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_set_mode(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_snapshot_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_spawn_subagent_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_steer(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_step_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_submit_approval_with_remember(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_submit_tool_result(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_submit_user_answer(void
    
);
int16_t uniffi_hearth_uniffi_checksum_method_hearthsession_upsert_tool_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_config_json(void
    
);
int16_t uniffi_hearth_uniffi_checksum_constructor_hearthsession_from_snapshot_json(void
    
);
int32_t ffi_hearth_uniffi_uniffi_contract_version(void
    
);