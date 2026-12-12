//! 入力 file の読み書き。形式は拡張子で決める。

/// 対応する file 形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    /// SegLST（JSON）。拡張子は `.seglst.json`
    SegLst,
    /// 1 行 1 segment の JSON。拡張子は `.jsonl`
    Jsonl,
    /// NIST の STM。拡張子は `.stm`
    Stm,
    /// NIST の RTTM。拡張子は `.rttm`
    Rttm,
    /// NIST の CTM。拡張子は `.ctm`
    Ctm,
    /// Lhotse の manifest
    Lhotse,
}
