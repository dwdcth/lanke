//! 单飞互斥流水线（纯状态机）。
//!
//! kata-ai 零 IO、零后台线程：本类型不建线程、不开网络，只维护「同一时刻至多
//! 一条讲解在飞」的状态与一个协作取消令牌；真正的传输（本地 llama-server 或
//! OpenAI 兼容端点）由上层注入 [`kata_engine::CoachTransport`] 实现。
//!
//! 生命周期：`begin(gen, node)` 占住通道（已占用则 [`crate::error::AiError::CoachBusy`]）
//! → [`CoachPipeline::drive`] 直通传输层流式回调（取消时传输返回错误）→
//! `finish(gen, node)` 全匹配才放行入库，防止过期/已中止的结果污染棋谱。

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use kata_core::NodeId;
use kata_engine::{CoachChunk, CoachRequest, CoachTransport, EngineError};

use crate::error::AiError;

/// 流水线状态：空闲，或记录在飞请求的 `(game_gen, node_id)` 用于过期校验。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PipelineState {
    Idle,
    Running { game_gen: u64, node_id: NodeId },
}

#[derive(Debug)]
pub struct CoachPipeline {
    state: PipelineState,
    cancel: Arc<AtomicBool>,
}

impl Default for CoachPipeline {
    fn default() -> Self {
        Self::new()
    }
}

impl CoachPipeline {
    pub fn new() -> Self {
        Self {
            state: PipelineState::Idle,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 占住通道。已在跑 → `Err(AiError::CoachBusy)`（上层据此提示「等它讲完」）。
    /// 成功时重置取消令牌为 false。
    pub fn begin(&mut self, game_gen: u64, node_id: NodeId) -> Result<(), AiError> {
        if matches!(self.state, PipelineState::Running { .. }) {
            return Err(AiError::CoachBusy);
        }
        self.cancel
            .store(false, std::sync::atomic::Ordering::Release);
        self.state = PipelineState::Running { game_gen, node_id };
        Ok(())
    }

    /// 中止在飞请求：置取消令牌并回到 Idle（传输层会在下一个分块处返回错误）。
    pub fn abort(&mut self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Release);
        self.state = PipelineState::Idle;
    }

    /// 收尾：`game_gen` 与 `node_id` 都与在飞请求匹配才回到 Idle 并返回 true。
    /// 不匹配或本来就 Idle → false——过期/已中止的结果绝不入库由调用方凭此判定。
    pub fn finish(&mut self, game_gen: u64, node_id: NodeId) -> bool {
        if self.state == (PipelineState::Running { game_gen, node_id }) {
            self.state = PipelineState::Idle;
            true
        } else {
            false
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, PipelineState::Running { .. })
    }

    /// 协作取消令牌（传给传输层；`abort` 置位后传输在分块间检查并返回错误）。
    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    /// 过期校验：`(game_gen, node_id)` 是否仍是当前在飞的请求。
    pub fn accepts(&self, game_gen: u64, node_id: NodeId) -> bool {
        self.state == (PipelineState::Running { game_gen, node_id })
    }

    /// 直通便利方法：把请求连同取消令牌交给传输层流式执行。
    /// 取消语义由传输实现负责（令牌置位时返回 `EngineError`，惯例为 Cancelled）。
    pub fn drive(
        &self,
        transport: &dyn CoachTransport,
        req: &CoachRequest,
        on_chunk: &mut dyn FnMut(CoachChunk),
    ) -> Result<String, EngineError> {
        transport.stream_completion(req, &self.cancel, on_chunk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    /// 测试用假传输：按片段吐出文本，分块间检查取消令牌——
    /// 置位后停止吐字并返回错误（模拟真实传输的取消语义）。
    struct FakeTransport {
        chunks: Vec<&'static str>,
        cancel_after: usize,
    }

    impl CoachTransport for FakeTransport {
        fn health_check(&self) -> Result<(), EngineError> {
            Ok(())
        }

        fn stream_completion(
            &self,
            _req: &CoachRequest,
            cancel: &AtomicBool,
            on_chunk: &mut dyn FnMut(CoachChunk),
        ) -> Result<String, EngineError> {
            let mut full = String::new();
            for (i, chunk) in self.chunks.iter().enumerate() {
                if cancel.load(Ordering::Acquire) || i >= self.cancel_after {
                    // 冻结契约：取消时传输层返回 EngineError::Cancelled
                    return Err(EngineError::Cancelled);
                }
                full.push_str(chunk);
                on_chunk(CoachChunk {
                    delta: chunk.to_string(),
                    done: false,
                });
            }
            on_chunk(CoachChunk {
                delta: String::new(),
                done: true,
            });
            Ok(full)
        }
    }

    fn req() -> CoachRequest {
        CoachRequest::new("sys", "user")
    }

    #[test]
    fn begin_is_exclusive_and_resets_cancel() {
        let mut p = CoachPipeline::new();
        assert!(!p.is_running());
        p.begin(1, NodeId(0)).expect("first begin");
        assert!(p.is_running());
        // 取消令牌残留为 true 时，begin 必须复位
        p.cancel_token().store(true, Ordering::Release);
        p.abort();
        assert!(!p.is_running());
        p.begin(1, NodeId(0)).expect("re-begin after abort");
        assert!(!p.cancel_token().load(Ordering::Acquire));
        // 已在跑 → CoachBusy
        let err = p.begin(2, NodeId(1)).unwrap_err();
        assert!(matches!(err, AiError::CoachBusy));
        assert!(p.is_running());
    }

    #[test]
    fn abort_makes_accepts_false_and_idle() {
        let mut p = CoachPipeline::new();
        p.begin(7, NodeId(3)).expect("begin");
        assert!(p.accepts(7, NodeId(3)));
        assert!(!p.accepts(8, NodeId(3)));
        assert!(!p.accepts(7, NodeId(4)));
        p.abort();
        assert!(!p.accepts(7, NodeId(3)));
        assert!(!p.is_running());
        assert!(p.cancel_token().load(Ordering::Acquire));
    }

    #[test]
    fn finish_requires_exact_match() {
        let mut p = CoachPipeline::new();
        // Idle 时 finish 恒 false
        assert!(!p.finish(1, NodeId(0)));
        p.begin(1, NodeId(0)).expect("begin");
        assert!(!p.finish(2, NodeId(0)), "wrong gen must not finish");
        assert!(p.is_running(), "mismatched finish keeps the slot");
        assert!(!p.finish(1, NodeId(1)), "wrong node must not finish");
        assert!(p.finish(1, NodeId(0)));
        assert!(!p.is_running());
        // 二次 finish（已 Idle）为 false
        assert!(!p.finish(1, NodeId(0)));
    }

    #[test]
    fn drive_streams_chunks_and_concatenates() {
        let mut p = CoachPipeline::new();
        p.begin(1, NodeId(0)).expect("begin");
        let transport = FakeTransport {
            chunks: vec!["这手不错，", "占了左下角。"],
            cancel_after: usize::MAX,
        };
        let mut seen = Vec::new();
        let full = p
            .drive(&transport, &req(), &mut |c| {
                seen.push(c.delta);
            })
            .expect("drive ok");
        assert_eq!(full, "这手不错，占了左下角。");
        // 末尾的 done 刷出是一个空 delta 分块（CoachChunk 约定）
        assert_eq!(
            seen,
            vec![
                "这手不错，".to_string(),
                "占了左下角。".to_string(),
                String::new()
            ]
        );
    }

    #[test]
    fn drive_honors_cancel_token() {
        let mut p = CoachPipeline::new();
        p.begin(1, NodeId(0)).expect("begin");
        let transport = FakeTransport {
            chunks: vec!["第一段，", "第二段。"],
            cancel_after: usize::MAX,
        };
        // 第一个分块回调里把令牌置位——传输应在下一分块前停下来
        let mut chunks = 0;
        let err = p
            .drive(&transport, &req(), &mut |_c| {
                chunks += 1;
                p.cancel_token().store(true, Ordering::Release);
            })
            .unwrap_err();
        assert_eq!(chunks, 1);
        assert!(matches!(err, EngineError::Cancelled));
        // abort 语义：取消 + Idle，过期结果不入库
        let mut p2 = CoachPipeline::new();
        p2.begin(1, NodeId(0)).expect("begin");
        p2.abort();
        assert!(!p2.finish(1, NodeId(0)));
    }

    #[test]
    fn cancel_via_abort_stops_transport() {
        let mut p = CoachPipeline::new();
        p.begin(3, NodeId(2)).expect("begin");
        let transport = FakeTransport {
            chunks: vec!["一段", "二段", "三段"],
            cancel_after: usize::MAX,
        };
        p.abort();
        let result = p.drive(&transport, &req(), &mut |_| {});
        assert!(result.is_err());
    }

    #[test]
    fn health_check_passthrough() {
        let transport = FakeTransport {
            chunks: vec![],
            cancel_after: usize::MAX,
        };
        assert!(transport.health_check().is_ok());
    }
}
