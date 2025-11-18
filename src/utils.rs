
extern crate bitcoin_origin;
extern crate bitcoin_hashes_origin;
extern crate bitcoin_hashes;

use shh::stdout as shh_stdout;
use tokio::time::{sleep, Duration};
use core::str::FromStr;
use bitcoin_hashes::Hash;
use bitcoin_hashes_origin::hex::{FromHex, ToHex};
use bitcoincore_rpc::{Client, Auth, RpcApi};
use bitcoin::consensus::{encode, deserialize};
use bitcoin::{
    Address, Amount, OutPoint, Transaction, TxIn, 
    TxOut, Txid, ScriptBuf, Witness, Sequence,
    EcdsaSighashType, secp256k1::{Message, SecretKey, rand}, sighash::SighashCache,
};
use bitvm::treepp::*;
use bitvm::bridge::scripts;
use bitvm::bridge::contexts::base;
use std::time:: Instant;
use crate::config;


pub async fn new_rpc_client() -> Client {
    let rpc = Client::new(config::RPC_URL, Auth::UserPass(config::RPCUSER.to_string(), config::RPCPASSWORD.to_string())).unwrap();
    rpc
}

pub fn dead_address() -> Address {
    Address::p2sh(&script!{OP_RETURN}.compile(), config::network()).unwrap()
} 

pub async fn wait_tx() {
    sleep(Duration::from_secs(config::TX_WAIT_TIME)).await;
} 

pub fn tx_wrapper(tx: &Transaction) -> String {
    encode::serialize_hex(tx)
}

pub fn tx_unwrapper(tx: &bitcoin_origin::Transaction) -> Transaction {
    let tx_bytes = bitcoin_origin::consensus::serialize(tx);
    deserialize(&tx_bytes).unwrap()
}

pub fn address_wrapper(address: &Address) -> bitcoin_origin::Address {
    bitcoin_origin::Address::from_str(&address.to_string()).unwrap()
}

pub fn amount_wrapper(amount: Amount) -> bitcoin_origin::Amount {
    bitcoin_origin::Amount::from_sat(amount.to_sat())
}

pub fn amount_unwrapper(amount: bitcoin_origin::Amount) -> Amount {
    Amount::from_sat(amount.to_sat())
}

pub fn txid_wrapper(txid: Txid) -> bitcoin_origin::Txid {
    let hash_hex = txid.to_hex();
    bitcoin_origin::Txid::from_hash(bitcoin_hashes_origin::sha256d::Hash::from_hex(&hash_hex).unwrap())
}

pub fn txid_unwrapper(txid: bitcoin_origin::Txid) -> Txid {
    let mut hash_bytes = hex::decode(txid.to_hex()).unwrap();
    hash_bytes.reverse();
    Txid::from_slice(hash_bytes.as_slice()).unwrap()
}

pub fn broadcast_tx(rpc: &Client, tx: &Transaction) {
    rpc.send_raw_transaction(tx_wrapper(tx)).expect("fail to broadcast_tx");
}

pub fn mint_block(rpc: &Client, block_num: u64) {
    // Show wallet info
    let wallet_info = rpc.get_wallet_info().expect("failed to get wallet info");
    println!("[mint_block] Using wallet: {}", wallet_info.wallet_name);

    // Generate a mining address
    let wallet_address = rpc.get_new_address(None, None)
        .expect("fail to generate wallet address");
    println!("[mint_block] Mining to address: {}", wallet_address);

    // Mine the block(s)
    let block_hashes = rpc.generate_to_address(block_num, &wallet_address)
        .expect("fail to mint block");

    // Show mined block IDs
    for bh in block_hashes {
        println!("[mint_block] Mined block hash: {}", bh);
    }
}


pub fn validate_tx(rpc: &Client, txid: Txid) {
    let start = Instant::now();
    // Allow generous time for RPC indexing in regtest environments
    // Increased timeout to allow extra mining attempts when a tx is stuck in mempool
    let timeout = Duration::from_secs(100);

    loop {
        // Prefer including mempool so newly-broadcast txs are visible immediately
        match rpc.get_tx_out(&txid_wrapper(txid), 0, Some(true)) {
            Ok(Some(info)) => {
                println!("[validate_tx] Checking txid: {}", txid);
                println!("[validate_tx] Confirmations: {}", info.confirmations);

                if info.confirmations > 0 {
                    // confirmed ✅
                    return;
                } else {
                    println!("[validate_tx] Transaction {} seen but has 0 confirmations (in mempool or index lag). Will mine one block to try include it.", txid);

                    // Try to force inclusion by mining one block. In regtest the miner
                    // can include mempool transactions; if it doesn't, continue the loop
                    // and try again until timeout.
                    mint_block(rpc, 1);
                }
            }
            Ok(None) => {
                println!("[validate_tx] No UTXO at vout 0 for txid {}", txid);

                // Diagnostic: is the tx in the mempool?
                match rpc.get_mempool_entry(&txid_wrapper(txid)) {
                    Ok(entry) => println!("[validate_tx] Found mempool entry: txid={} vsize={} fees={:?}", txid, entry.vsize, entry.fees),
                    Err(_) => println!("[validate_tx] txid {} not found in mempool", txid),
                }

                // Diagnostic: does raw transaction exist (mempool or chain)?
                match rpc.get_raw_transaction(&txid_wrapper(txid), None) {
                    Ok(_) => println!("[validate_tx] Raw transaction exists for {} (mempool or chain).", txid),
                    Err(e) => println!("[validate_tx] get_raw_transaction failed for {}: {:?}", txid, e),
                }
            }
            Err(e) => {
                println!("[validate_tx] RPC get_tx_out error for {}: {:?}", txid, e);
            }
        }

        if start.elapsed() > timeout {
            panic!(
                "[validate_tx] Transaction {} not confirmed after {} seconds",
                txid,
                timeout.as_secs()
            );
        }

        // Backoff a bit to allow RPC/bitcoind indexing to catch up
        std::thread::sleep(Duration::from_millis(500));
    }
}
pub fn get_utxo_value(rpc: &Client, txid: Txid, vout: u32) -> Amount {
    let res = rpc.get_tx_out(&txid_wrapper(txid), vout, None).expect("fail to get tx out");
    amount_unwrapper(res.expect("fail when get_utxo_value: no such outpoint").value)
}

pub fn get_raw_tx(rpc: &Client, txid: Txid) -> Transaction {
    tx_unwrapper(&rpc.get_raw_transaction(&txid_wrapper(txid), None).unwrap())
}

pub fn decode_txid(txid_hex: &str) -> Result<Txid, std::string::String> {
    let mut txid_bytes = match hex::decode(txid_hex) {
        Ok(v) => v,
        Err(e) => return Err(format!("fail to decode txid: {:?}: {:?}", txid_hex, e)),
    };
    txid_bytes.reverse();
    match Txid::from_slice(txid_bytes.as_slice()) {
        Ok(v) => Ok(v),
        Err(e) => Err(format!("invalid txid: {:?}: {:?}", txid_hex, e)),
    }
}

pub fn generate_stub_outpoint_batch(
    rpc: &Client,
    funding_utxo_addresses: &Vec<Address>,
    input_values: &Vec<Amount>,
) -> Vec<OutPoint> { 
    // init fund
    assert!(funding_utxo_addresses.len() == input_values.len());
    let res_num = funding_utxo_addresses.len() as u32;
    let total_amount = input_values.iter().map(|amount| amount.to_sat()).sum::<u64>() + 1_000_000;
    let network = config::network();
    let tmp_secret = SecretKey::new(&mut rand::thread_rng()).secret_bytes().to_hex();
    let (secp, keypair, public_key) = base::generate_keys_from_secret(network, &tmp_secret);
    let bulk_address = scripts::generate_pay_to_pubkey_script_address(network, &public_key);
    let fund_outpoint = fund_utxo(rpc, &bulk_address, Amount::from_sat(total_amount));  
    
    // construct bulk tx
    let bulk_input = vec![
        TxIn {
            previous_output: fund_outpoint,
            script_sig: ScriptBuf::new(),
            sequence: Sequence::MAX,
            witness: Witness::default(),
        },
    ];
    let bulk_output = funding_utxo_addresses.iter()
        .zip(input_values.iter())
        .map(|(addr, amt)| TxOut { value: *amt, script_pubkey: addr.script_pubkey()})
        .collect();
    let mut bulk_tx = Transaction{
        version: bitcoin::transaction::Version(2),
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: bulk_input,
        output: bulk_output,
    };

    // sign 
    let scr = scripts::generate_pay_to_pubkey_script(&public_key);
    let value = Amount::from_sat(total_amount);
    let sighash_type = EcdsaSighashType::All;
    let mut sighash_cache = SighashCache::new(&mut bulk_tx);
    let sighash = sighash_cache
        .p2wsh_signature_hash(0, &scr, value, sighash_type)
        .expect("Failed to construct sighash");
    let signature = secp.sign_ecdsa(&Message::from(sighash), &keypair.secret_key());
    let signature = bitcoin::ecdsa::Signature {
        signature,
        sighash_type,
    };
    bulk_tx.input[0].witness.push_ecdsa_signature(&signature);
    bulk_tx.input[0].witness.push(scr);

    // broadcast FIRST, then mine
    broadcast_tx(rpc, &bulk_tx);
    std::thread::sleep(std::time::Duration::from_millis(500)); // small pause for mempool indexing
    mint_block(rpc, 2);
    let txid = bulk_tx.compute_txid();
    (0..res_num).map(|vout| OutPoint{txid,vout}).collect()
}

pub fn generate_stub_outpoint(
    rpc: &Client,
    funding_utxo_address: &Address,
    input_value: Amount,
) -> OutPoint {
    fund_utxo(rpc, funding_utxo_address, input_value)
}

pub fn fund_utxo(rpc: &Client, address: &Address, amount: Amount) -> OutPoint {
    let txid = rpc.send_to_address(&address_wrapper(address), amount_wrapper(amount), None, None, None, None, None, None).unwrap();
    let txinfo = rpc.get_transaction(&txid, None).unwrap();
    OutPoint {
        txid: txid_unwrapper(txid),
        vout: txinfo.details[0].vout,
    }
}

pub fn suppress_output<F>(f: F)
where
    F: FnOnce(),
{
    let shh = shh_stdout().unwrap();
    f();  
    drop(shh);
}